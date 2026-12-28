//! The packages of a project as an SBOM, a list that other programs can read. In the format CycloneDX 1.6.

use jiff::Timestamp;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::licenses::is_standard;
use super::lockfiles::GO_ITSELF;
use super::packages::{Ecosystem, Package, Packages};
use crate::project::Project;

/// What the list calls the project itself.
const PROJECT: &str = "project";

pub(crate) fn write(project: &Project, packages: &Packages, now: Timestamp) -> Value {
    let names: Vec<String> = packages.all.iter().map(address).collect();
    let asked = packages.all.iter().zip(&names).filter(|(package, _)| package.is_asked).map(|(_, name)| name);
    let mut needs = vec![json!({"ref": PROJECT, "dependsOn": asked.collect::<Vec<_>>()})];
    // Without anything, it would say that a package needs none, and not of all lockfiles that is known.
    let known = packages.needs.iter().zip(&names).filter(|(needs, _)| !needs.is_empty());
    needs.extend(known.map(|(needs, name)| {
        json!({"ref": name, "dependsOn": needs.iter().map(|at| &names[*at]).collect::<Vec<_>>()})
    }));
    let components: Vec<Value> =
        packages.all.iter().zip(&names).map(|(package, name)| component(package, name)).collect();
    let time = now.strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let itself = json!({"type": "application", "name": "sidestack", "version": env!("CARGO_PKG_VERSION")});
    let mut list = json!({
        "$schema": "http://cyclonedx.org/schema/bom-1.6.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": "",
        "version": 1,
        "metadata": {
            "timestamp": time,
            "tools": {"components": [itself]},
            "component": {"type": "application", "bom-ref": PROJECT, "name": project.name},
        },
        "components": components,
        "dependencies": needs,
    });
    list["serialNumber"] = serial(&list).into();
    list
}

fn component(package: &Package, address: &str) -> Value {
    let Package { ecosystem, name, version, from, license, files, is_dev, .. } = package;
    let mut component = json!({
        "type": "library",
        "bom-ref": address,
        "name": name,
        "version": version,
        // What only work on the project needs isn't in what others get.
        "scope": if *is_dev { "excluded" } else { "required" },
        "purl": address,
        "properties": files.iter().map(|file| json!({"name": "sidestack:lockfile", "value": file})).collect::<Vec<_>>(),
    });
    if let (Ecosystem::Npm, Some((group, name))) = (ecosystem, name.split_once('/')) {
        (component["group"], component["name"]) = (group.into(), name.into());
    }
    if let Some(license) = license {
        component["licenses"] = match is_standard(license) {
            true => json!([{"expression": license}]),
            false => json!([{"license": {"name": license}}]),
        };
    }
    if let Some(from) = from {
        component["externalReferences"] = json!([{"type": "vcs", "url": from}]);
    }
    component
}

/// What all programs that deal with packages call it, such as `pkg:npm/%40a/b@1.2.3`. See the specification of purl.
fn address(package: &Package) -> String {
    let Package { ecosystem, name, version, from, .. } = package;
    let (kind, v) = match ecosystem {
        Ecosystem::Rust => ("cargo", ""),
        Ecosystem::Npm => ("npm", ""),
        Ecosystem::Python => ("pypi", ""),
        Ecosystem::Go => ("golang", if name == GO_ITSELF { "" } else { "v" }),
    };
    let name = if *ecosystem == Ecosystem::Go { name.to_lowercase() } else { name.clone() };
    let from = from.as_ref().map(|from| format!("?vcs_url={}", escaped(from, ""))).unwrap_or_default();
    format!("pkg:{kind}/{}@{v}{}{from}", escaped(&name, "/"), escaped(version, ""))
}

/// `keep` are signs that may stay besides those that always do.
fn escaped(text: &str, keep: &str) -> String {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "-._~:".contains(c) || keep.contains(c);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_plain(c) {
            out.push(c);
        } else {
            let mut bytes = [0; 4];
            c.encode_utf8(&mut bytes).bytes().for_each(|byte| out += &format!("%{byte:02X}"));
        }
    }
    out
}

/// A number for this list that no other one has. The time is part of the list.
fn serial(list: &Value) -> String {
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&Sha256::digest(list.to_string())[..16]);
    // Version 8 is for those that are made in a way of one's own.
    (bytes[6], bytes[8]) = (bytes[6] & 0x0f | 0x80, bytes[8] & 0x3f | 0x80);
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let parts = [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]];
    format!("urn:uuid:{}", parts.join("-"))
}
