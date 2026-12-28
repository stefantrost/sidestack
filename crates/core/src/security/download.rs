//! Downloads the public lists of known holes. What is asked for depends only on the languages of a project.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use serde::Deserialize;
use serde::de::IgnoredAny;
use ureq::Agent;
use zip::ZipArchive;

use super::lists::{Known, Span};
use super::lockfiles::python_name;
use super::packages::Ecosystem;
use super::versions::Version;
use crate::parallel;

/// Where the lists are.
#[derive(Debug, Clone)]
pub struct Sources {
    pub holes: String,
    pub exploited: String,
    pub likelihoods: String,
}

impl Default for Sources {
    fn default() -> Sources {
        Sources {
            holes: "https://storage.googleapis.com/osv-vulnerabilities".into(),
            exploited: "https://www.cisa.gov/sites/default/files/feeds/known_exploited_vulnerabilities.json"
                .into(),
            likelihoods: "https://epss.empiricalsecurity.com/epss_scores-current.csv.gz".into(),
        }
    }
}

/// A hole in a package.
pub(crate) struct Listed {
    pub id: String,
    pub package: String,
    pub known: Known,
}

#[derive(Deserialize)]
struct Record {
    id: String,
    #[serde(default)]
    modified: String,
    withdrawn: Option<IgnoredAny>,
    #[serde(default)]
    aliases: Vec<String>,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    affected: Vec<Affected>,
}

#[derive(Deserialize)]
struct Affected {
    package: Option<Named>,
    #[serde(default)]
    ranges: Vec<Range>,
    #[serde(default)]
    versions: Vec<String>,
    database_specific: Option<Specific>,
}

#[derive(Deserialize)]
struct Named {
    ecosystem: String,
    name: String,
}

#[derive(Deserialize)]
struct Specific {
    informational: Option<String>,
}

#[derive(Deserialize)]
struct Range {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    events: Vec<Event>,
}

/// One of these.
#[derive(Deserialize)]
struct Event {
    introduced: Option<String>,
    fixed: Option<String>,
    last_affected: Option<String>,
}

impl Event {
    fn version(&self) -> Version {
        let version = self.introduced.as_ref().or(self.fixed.as_ref()).or(self.last_affected.as_ref());
        Version::new(version.map_or("0", String::as_str))
    }
}

impl Record {
    /// What it says about packages of this ecosystem. Nothing when it was taken back.
    fn listed(self, ecosystem: Ecosystem) -> Vec<Listed> {
        let Record { id, aliases, mut summary, affected, withdrawn, .. } = self;
        if id.starts_with("MAL-") {
            // Says only that, 226,000 times.
            summary.clear();
        }
        let known = affected.into_iter().filter(|_| withdrawn.is_none()).filter_map(|affected| {
            let package = affected.package.filter(|package| package.ecosystem == ecosystem.id())?;
            let spans: Vec<Span> =
                affected.ranges.into_iter().filter(|r| r.kind != "GIT").flat_map(spans).collect();
            // With spans, they say the same, and are most of a list.
            let versions = if spans.is_empty() { affected.versions } else { Vec::new() };
            let notice = affected.database_specific.and_then(|specific| specific.informational);
            let name = if ecosystem == Ecosystem::Python { python_name(&package.name) } else { package.name };
            Some((name, Known { names: aliases.clone(), summary: summary.clone(), spans, versions, notice }))
        });
        let mut all: Vec<Listed> = Vec::new();
        for (package, known) in known {
            // A package can be there several times, with other versions.
            match all.iter_mut().find(|listed| listed.package == package) {
                Some(listed) => {
                    listed.known.spans.extend(known.spans);
                    listed.known.versions.extend(known.versions);
                }
                None => all.push(Listed { id: id.clone(), package, known }),
            }
        }
        all
    }
}

/// Each `introduced` begins one, up to the next `fixed` or `last_affected`.
fn spans(mut range: Range) -> Vec<Span> {
    range.events.sort_by_cached_key(Event::version);
    let mut spans: Vec<Span> = Vec::new();
    for event in range.events {
        let is_open = spans.last().is_some_and(|span| span.fixed.is_none() && span.last.is_none());
        match (event.introduced, spans.last_mut().filter(|_| is_open)) {
            (Some(from), None) => spans.push(Span { from, ..Span::default() }),
            (None, Some(span)) => (span.fixed, span.last) = (event.fixed, event.last_affected),
            _ => {}
        }
    }
    spans
}

fn agent() -> Agent {
    let config = Agent::config_builder().timeout_connect(Some(Duration::from_secs(10)));
    // For the largest list on a slow line.
    config.timeout_global(Some(Duration::from_secs(1200))).build().into()
}

/// All holes of an ecosystem, each handed to `take`. Returns when the latest of them changed.
pub(crate) fn all_holes(
    sources: &Sources,
    ecosystem: Ecosystem,
    take: &mut dyn FnMut(Listed) -> Result<()>,
) -> Result<String> {
    let mut reply = agent().get(format!("{}/{}/all.zip", sources.holes, ecosystem.id())).call()?;
    // Too large to hold, and an archive is read from its end.
    let mut file: File = tempfile::tempfile()?;
    io::copy(&mut reply.body_mut().as_reader(), &mut file)?;
    file.seek(SeekFrom::Start(0))?;
    let mut archive = ZipArchive::new(BufReader::new(file)).context("the list is damaged")?;
    let (mut latest, mut text) = (String::new(), Vec::new());
    for at in 0..archive.len() {
        text.clear();
        archive.by_index(at)?.read_to_end(&mut text)?;
        // One that nobody can read must not hide all others.
        let Ok(record) = serde_json::from_slice::<Record>(&text) else { continue };
        if record.modified > latest {
            latest.clone_from(&record.modified);
        }
        record.listed(ecosystem).into_iter().try_for_each(&mut *take)?;
    }
    if latest.is_empty() {
        bail!("the list is empty");
    }
    Ok(latest)
}

/// Which holes changed after `latest`, with the time, the newest first. `None` when these are more than `most`.
pub(crate) fn changed(
    sources: &Sources,
    ecosystem: Ecosystem,
    latest: &str,
    most: usize,
) -> Result<Option<Vec<(String, String)>>> {
    let mut reply = agent().get(format!("{}/{}/modified_id.csv", sources.holes, ecosystem.id())).call()?;
    let mut changed = Vec::new();
    // Only the beginning is read, as the list of npm has 9 MB of this.
    for line in BufReader::new(reply.body_mut().as_reader()).lines() {
        let line = line?;
        let Some((time, id)) = line.split_once(',') else { continue };
        if to_the_second(time) <= to_the_second(latest) {
            break;
        }
        if changed.len() == most {
            return Ok(None);
        }
        changed.push((time.to_owned(), id.to_owned()));
    }
    Ok(Some(changed))
}

/// Both sides write fractions of a second in different ways.
fn to_the_second(time: &str) -> &str {
    time.get(.."2026-12-28T00:00:00".len()).unwrap_or(time)
}

/// Holes by their first names, and what is known of each. Nothing for one that is gone.
pub(crate) fn holes(
    sources: &Sources,
    ecosystem: Ecosystem,
    ids: &[String],
) -> Result<Vec<(String, Vec<Listed>)>> {
    let agent = agent();
    parallel::map(ids, |id| {
        let reply = agent.get(format!("{}/{}/{id}.json", sources.holes, ecosystem.id())).call();
        let listed = match reply {
            Err(ureq::Error::StatusCode(404)) => Vec::new(),
            reply => reply?.body_mut().read_json::<Record>()?.listed(ecosystem),
        };
        Ok((id.clone(), listed))
    })
}

/// The CVEs that attackers are known to use.
pub(crate) fn exploited(sources: &Sources) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct List {
        vulnerabilities: Vec<Entry>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Entry {
        #[serde(rename = "cveID")]
        cve: String,
    }
    let mut reply = agent().get(&sources.exploited).call()?;
    let list: List = serde_json::from_reader(reply.body_mut().as_reader())?;
    Ok(list.vulnerabilities.into_iter().map(|entry| entry.cve).collect())
}

/// How likely each CVE is used in the next 30 days, from 0 to 1.
pub(crate) fn likelihoods(sources: &Sources) -> Result<Vec<(String, f32)>> {
    let mut reply = agent().get(&sources.likelihoods).call()?;
    let mut all = Vec::new();
    for line in BufReader::new(GzDecoder::new(reply.body_mut().as_reader())).lines() {
        let line = line?;
        // Above the lines `CVE-...,likelihood,percentile` are two about the list.
        let mut parts = line.split(',');
        if let (Some(cve), Some(Ok(likelihood))) = (parts.next(), parts.next().map(str::parse)) {
            all.push((cve.to_owned(), likelihood));
        }
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_says_which_versions_have_the_hole() {
        let record = r#"{"id": "GHSA-1", "modified": "2026-01-01T00:00:00Z", "aliases": ["CVE-1"], "summary": "Bad",
            "affected": [
                {"package": {"ecosystem": "PyPI", "name": "My_App"}, "versions": ["1.0"], "ranges": [
                    {"type": "GIT", "events": [{"introduced": "abc"}]},
                    {"type": "ECOSYSTEM", "events": [{"fixed": "1.2"}, {"introduced": "0"}, {"introduced": "2.0"}]}]},
                {"package": {"ecosystem": "PyPI", "name": "my-app"}, "ranges": [
                    {"type": "ECOSYSTEM", "events": [{"introduced": "1.5"}, {"last_affected": "1.6"}]}]},
                {"package": {"ecosystem": "npm", "name": "other"}, "versions": ["1.0.0"]}]}"#;
        let read = || serde_json::from_str::<Record>(record).unwrap();
        let listed = read().listed(Ecosystem::Python);
        assert_eq!((listed.len(), &*listed[0].package), (1, "my-app"));
        let known = &listed[0].known;
        assert!(known.versions.is_empty() && known.names == ["CVE-1"]);
        for (version, is_in) in [("1.1", true), ("1.2", false), ("1.6", true), ("1.7", false), ("2.1", true)]
        {
            assert_eq!(known.affects(version), is_in, "{version}");
        }
        assert_eq!(read().listed(Ecosystem::Npm)[0].known.versions, ["1.0.0"]);
        let withdrawn = record.replacen('{', r#"{"withdrawn": "2026-01-01T00:00:00Z","#, 1);
        assert!(serde_json::from_str::<Record>(&withdrawn).unwrap().listed(Ecosystem::Npm).is_empty());
    }
}
