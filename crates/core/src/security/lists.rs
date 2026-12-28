//! Public lists of known holes, kept in a database in the data folder: OSV has the holes, KEV those that attackers are
//! known to use, and EPSS how likely that is in the next 30 days. Asking for them tells nobody which packages a project
//! has, only which languages.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::download::{self, Listed, Sources};
use super::packages::Ecosystem;
use super::versions::Version;

const FILE: &str = "known-holes.db";
/// Raise when a table changes. All is downloaded anew then.
const LAYOUT: i32 = 1;
/// How long lists are good enough, in seconds.
pub(crate) const FRESH: i64 = 86_400;
/// With more changes than this, all of a list is downloaded.
const CHANGES: usize = 4000;
/// The names of the lists that are about all ecosystems.
const EXPLOITED: &str = "KEV";
const LIKELIHOODS: &str = "EPSS";

const TABLES: &str = "
    CREATE TABLE lists (name TEXT PRIMARY KEY, fetched INTEGER NOT NULL, latest TEXT NOT NULL);
    CREATE TABLE holes (ecosystem TEXT, package TEXT, id TEXT, about TEXT NOT NULL,
                        PRIMARY KEY (ecosystem, package, id)) WITHOUT ROWID;
    CREATE INDEX holes_by_id ON holes (ecosystem, id);
    CREATE TABLE exploited (cve TEXT PRIMARY KEY) WITHOUT ROWID;
    CREATE TABLE likelihoods (cve TEXT PRIMARY KEY, likelihood REAL NOT NULL) WITHOUT ROWID;";

/// A hole in some versions of a package.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Known {
    /// Its other names, such as a CVE.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    /// Single versions, where there are no spans.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<String>,
    /// What it is instead of a hole, such as `unmaintained`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
}

/// Versions from one on, up to the one that closes the hole, or through the last one that has it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Span {
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
}

impl Known {
    pub(crate) fn affects(&self, version: &str) -> bool {
        let this = Version::new(version);
        let is_in = |span: &Span| {
            this >= Version::new(&span.from)
                && span.fixed.as_ref().is_none_or(|fixed| this < Version::new(fixed))
                && span.last.as_ref().is_none_or(|last| this <= Version::new(last))
        };
        self.spans.iter().any(is_in) || self.versions.iter().any(|one| one == version)
    }
}

pub(crate) struct Lists {
    db: Connection,
}

impl Lists {
    /// `None` when nothing was ever downloaded, and `is_new` doesn't ask for a new database.
    pub(crate) fn open(data: &Path, is_new: bool) -> Result<Option<Lists>> {
        let file = data.join(FILE);
        if !is_new && !file.exists() {
            return Ok(None);
        }
        fs::create_dir_all(data)?;
        let mut db = Connection::open(&file).with_context(|| format!("can't open {}", file.display()))?;
        // The command and the app may both be at it.
        db.busy_timeout(Duration::from_secs(60))?;
        // A download takes a while, and reading goes on meanwhile.
        db.pragma_update(None, "journal_mode", "WAL")?;
        let layout: i32 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if layout != LAYOUT {
            let change = db.transaction()?;
            for table in ["lists", "holes", "exploited", "likelihoods"] {
                change.execute_batch(&format!("DROP TABLE IF EXISTS {table}"))?;
            }
            change.execute_batch(TABLES)?;
            change.pragma_update(None, "user_version", LAYOUT)?;
            change.commit()?;
        }
        Ok(Some(Lists { db }))
    }

    /// When a list was last brought up to date, and what is the latest in it.
    fn state(&self, name: &str) -> Result<Option<(i64, String)>> {
        let ask = "SELECT fetched, latest FROM lists WHERE name = ?1";
        Ok(self.db.query_row(ask, [name], |row| Ok((row.get(0)?, row.get(1)?))).optional()?)
    }

    /// When the oldest of the lists about these was last brought up to date. `None` when one is missing.
    pub(crate) fn time(&self, ecosystems: &[Ecosystem]) -> Result<Option<Timestamp>> {
        let mut oldest = i64::MAX;
        for name in ecosystems.iter().map(|ecosystem| ecosystem.id()).chain([EXPLOITED, LIKELIHOODS]) {
            let Some((fetched, _)) = self.state(name)? else { return Ok(None) };
            oldest = oldest.min(fetched);
        }
        Ok(Some(Timestamp::from_second(oldest)?))
    }

    /// Downloads what is missing or from another day.
    pub(crate) fn refresh(
        &mut self,
        sources: &Sources,
        ecosystems: &[Ecosystem],
        now: Timestamp,
    ) -> Result<()> {
        let now = now.as_second();
        for ecosystem in ecosystems {
            let known = self.state(ecosystem.id())?;
            if known.as_ref().is_none_or(|(fetched, _)| now - fetched >= FRESH) {
                self.refresh_holes(sources, *ecosystem, known.map(|(_, latest)| latest), now).with_context(
                    || format!("can't get the known holes of {} packages", ecosystem.label()),
                )?;
            }
        }
        for (name, refresh) in [
            (EXPLOITED, Lists::refresh_exploited as fn(&mut Lists, &Sources, i64) -> Result<()>),
            (LIKELIHOODS, Lists::refresh_likelihoods),
        ] {
            if self.state(name)?.is_none_or(|(fetched, _)| now - fetched >= FRESH) {
                refresh(self, sources, now).with_context(|| format!("can't get the list {name}"))?;
            }
        }
        Ok(())
    }

    /// Takes only what has changed since `latest`, unless that is a lot.
    fn refresh_holes(
        &mut self,
        sources: &Sources,
        ecosystem: Ecosystem,
        latest: Option<String>,
        now: i64,
    ) -> Result<()> {
        let changed = match &latest {
            Some(latest) => download::changed(sources, ecosystem, latest, CHANGES)?,
            None => None,
        };
        let change = self.db.transaction()?;
        let latest = match (changed, latest) {
            (Some(changed), Some(latest)) => {
                let newest = changed.first().map_or(latest, |(time, _)| time.clone());
                put_changed(&change, sources, ecosystem, changed)?;
                newest
            }
            _ => {
                change.execute("DELETE FROM holes WHERE ecosystem = ?1", [ecosystem.id()])?;
                download::all_holes(sources, ecosystem, &mut |listed| put(&change, ecosystem, listed))?
            }
        };
        note(&change, ecosystem.id(), now, &latest)?;
        Ok(change.commit()?)
    }

    fn refresh_exploited(&mut self, sources: &Sources, now: i64) -> Result<()> {
        let all = download::exploited(sources)?;
        ensure!(!all.is_empty(), "it is empty");
        let change = self.db.transaction()?;
        change.execute("DELETE FROM exploited", [])?;
        for cve in all {
            change.execute("INSERT OR IGNORE INTO exploited VALUES (?1)", [cve])?;
        }
        note(&change, EXPLOITED, now, "")?;
        Ok(change.commit()?)
    }

    fn refresh_likelihoods(&mut self, sources: &Sources, now: i64) -> Result<()> {
        let all = download::likelihoods(sources)?;
        ensure!(!all.is_empty(), "it is empty");
        let change = self.db.transaction()?;
        change.execute("DELETE FROM likelihoods", [])?;
        let mut insert = change.prepare("INSERT OR REPLACE INTO likelihoods VALUES (?1, ?2)")?;
        for (cve, likelihood) in all {
            insert.execute(params![cve, likelihood])?;
        }
        drop(insert);
        note(&change, LIKELIHOODS, now, "")?;
        Ok(change.commit()?)
    }

    /// All holes that any version of a package has, by their first name.
    pub(crate) fn holes(&self, ecosystem: Ecosystem, package: &str) -> Result<Vec<(String, Known)>> {
        let ask = "SELECT id, about FROM holes WHERE ecosystem = ?1 AND package = ?2 ORDER BY id";
        let mut ask = self.db.prepare_cached(ask)?;
        let rows = ask.query_map([ecosystem.id(), package], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            row.map_err(Into::into).and_then(|(id, about)| Ok((id, serde_json::from_str(&about)?)))
        })
        .collect()
    }

    /// Of these names, those that attackers are known to use, and how likely that is for each.
    pub(crate) fn rated<'a>(
        &self,
        names: impl Iterator<Item = &'a str>,
    ) -> Result<(HashSet<&'a str>, HashMap<&'a str, f32>)> {
        let mut exploited = self.db.prepare_cached("SELECT 1 FROM exploited WHERE cve = ?1")?;
        let mut likely = self.db.prepare_cached("SELECT likelihood FROM likelihoods WHERE cve = ?1")?;
        let (mut used, mut likelihoods) = (HashSet::new(), HashMap::new());
        for name in names.filter(|name| name.starts_with("CVE-")) {
            if exploited.exists([name])? {
                used.insert(name);
            }
            likelihoods
                .extend(likely.query_row([name], |row| row.get(0)).optional()?.map(|found| (name, found)));
        }
        Ok((used, likelihoods))
    }
}

/// Takes the holes that changed anew. One that is gone was taken back.
fn put_changed(
    change: &Transaction,
    sources: &Sources,
    ecosystem: Ecosystem,
    changed: Vec<(String, String)>,
) -> Result<()> {
    let ids: Vec<String> = changed.into_iter().map(|(_, id)| id).collect();
    for (id, listed) in download::holes(sources, ecosystem, &ids)? {
        change.execute("DELETE FROM holes WHERE ecosystem = ?1 AND id = ?2", [ecosystem.id(), &id])?;
        listed.into_iter().try_for_each(|listed| put(change, ecosystem, listed))?;
    }
    Ok(())
}

fn put(change: &Transaction, ecosystem: Ecosystem, Listed { id, package, known }: Listed) -> Result<()> {
    let mut insert = change.prepare_cached("INSERT OR REPLACE INTO holes VALUES (?1, ?2, ?3, ?4)")?;
    insert.execute(params![ecosystem.id(), package, id, serde_json::to_string(&known)?])?;
    Ok(())
}

fn note(change: &Transaction, name: &str, now: i64, latest: &str) -> Result<()> {
    change.execute("INSERT OR REPLACE INTO lists VALUES (?1, ?2, ?3)", params![name, now, latest])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hole_is_in_the_versions_of_its_spans() {
        let span = |from: &str, fixed: Option<&str>, last: Option<&str>| Span {
            from: from.into(),
            fixed: fixed.map(Into::into),
            last: last.map(Into::into),
        };
        let spans = vec![span("0", Some("1.2"), None), span("2.0.0-alpha", None, Some("2.4"))];
        let hole = Known { spans, ..Known::default() };
        for (version, is_in) in [
            ("0.1.0", true),
            ("1.1.9", true),
            ("1.2.0-rc.1", true),
            ("1.2.0", false),
            ("1.9.0", false),
            ("2.0.0-beta", true),
            ("2.4.0", true),
            ("2.4.1", false),
        ] {
            assert_eq!(hole.affects(version), is_in, "{version}");
        }
        let hole = Known { versions: vec!["1.0.3".into()], ..Known::default() };
        assert!(hole.affects("1.0.3") && !hole.affects("1.0.2"));
        assert!(!Known::default().affects("1"));
    }
}
