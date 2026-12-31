//! `--index-nominal-facts-v1`: atto-index facts-v1 of one nominal source.
//!
//! Functions, parameters, guards and statement sites, with the keys and
//! positions that coverage objects count (`frontend/nominal_coverage.rs`). The
//! ordinary checker accepts the program first. No code is generated. Every
//! function is partial: what is not exported is listed in its `gaps`.
use crate::{index_declarations_v1::logical_unit, nominal_frontend as nominal};
use orescranelift::sha256::hex_digest;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// As atto-source.rs words it.
const MATCH_GAP: &str = "match arms are guarded by the subject only";

fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => write!(out, "\\u{:04x}", c as u32).expect("a string"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn list(items: impl Iterator<Item = String>) -> String {
    let items: Vec<_> = items.map(|item| quoted(&item)).collect();
    format!("[{}]", items.join(","))
}
fn guard_key(function: &str, number: Option<usize>) -> String {
    number.map_or_else(|| "null".into(), |n| quoted(&format!("{function}/g{n}")))
}

pub(crate) fn emit(source: &str, unit: &str) -> Result<String, String> {
    if !logical_unit(unit) || source.starts_with('\u{feff}') || source.contains('\0') {
        return Err("invalid source or logical unit identity".into());
    }
    // Facts never accept more than the ordinary compiler does.
    nominal::parse(source, &[])?;
    let (_, inventory) = nominal::parse_covered(source)
        .map_err(|e| e.replace("E_COVERAGE_UNSUPPORTED", "E_INDEX_UNSUPPORTED"))?;
    facts(source, unit, &inventory)
}

fn facts(source: &str, unit: &str, inventory: &nominal::Inventory) -> Result<String, String> {
    let mut sites: BTreeMap<&str, Vec<&nominal::CoverSite>> = BTreeMap::new();
    for site in &inventory.sites {
        sites.entry(&site.function).or_default().push(site);
    }
    let mut guards: BTreeMap<&str, Vec<&nominal::CoverGuard>> = BTreeMap::new();
    for guard in &inventory.guards {
        guards.entry(&guard.function).or_default().push(guard);
    }
    let mut out = String::new();
    macro_rules! record {
        ($($part:tt)*) => {{
            out.push_str(&format!($($part)*));
            out.push('\n');
        }};
    }
    record!(
        r#"{{"kind":"unit","schema":"atto-index-facts-v1","unit":{},"source_sha256":"{}","compiler":"atto-source.cranelift","compiler_version":"cranelift-nominal-sites-v1","compiler_git_sha":null,"outcome":"accepted","diagnostic":null,"precision":"start-pos","lines":{}}}"#,
        quoted(unit),
        hex_digest(source.as_bytes()),
        source.lines().count(),
    );
    let mut known = BTreeSet::new();
    for signature in &inventory.signatures {
        let id = signature.function.as_str();
        if !known.insert(id) {
            return Err("E_INDEX_UNSUPPORTED: two functions share a name and arity".into());
        }
        let guards = guards.get(id).map_or(&[][..], Vec::as_slice);
        // The entry comes first. Arms are described by the guards.
        let Some((entry, sites)) = sites.get(id).and_then(|sites| sites.split_first()) else {
            return Err(format!(
                "E_INDEX_INVENTORY: {id} has no entry (compiler bug)"
            ));
        };
        let statements: Vec<_> = sites.iter().filter(|site| site.kind != "branch").collect();
        let mut gaps = vec!["calls-not-exported", "locals-and-references-not-exported"];
        if !guards.is_empty() {
            gaps.push("guard-reads-not-exported");
        }
        if guards.iter().any(|guard| guard.form == "match") {
            gaps.push(MATCH_GAP);
        }
        let (line, column) = (entry.line, entry.column);
        record!(
            r#"{{"kind":"function","id":{},"qname":{},"arity":{},"owner":{},"ret":{},"suspends":false,"line":{line},"col":{column},"end_line":{},"coverage":"partial","gaps":{},"rejected":null}}"#,
            quoted(id),
            quoted(id.rsplit_once('/').map_or(id, |(name, _)| name)),
            signature.params.len(),
            signature
                .class
                .as_ref()
                .map_or_else(|| quoted("top"), |class| quoted(&format!("class:{class}"))),
            quoted(&signature.result),
            statements.last().map_or(line, |site| site.line),
            list(gaps.into_iter().map(String::from)),
        );
        let receiver = signature.receiver.as_ref().zip(signature.class.as_ref());
        let receiver = receiver.map(|(name, class)| (name, class, "self", "null".to_owned()));
        let params = signature.params.iter().enumerate();
        let params = params.map(|(i, (name, ty))| (name, ty, "param", i.to_string()));
        // `mutable` is about assigning the name again, which no formal allows.
        for (name, ty, role, index) in receiver.into_iter().chain(params) {
            record!(
                r#"{{"kind":"binding","id":{},"fn":{},"name":{},"type":{},"mutable":false,"role":"{role}","param_index":{index},"line":{line},"col":{column}}}"#,
                quoted(&format!("{id}#{name}@0")),
                quoted(id),
                quoted(name),
                quoted(ty),
            );
        }
        for guard in guards {
            record!(
                r#"{{"kind":"guard","id":{},"fn":{},"parent":{},"form":"{}","arm":{},"line":{},"col":{},"text":{},"reads":[],"negates":{}}}"#,
                guard_key(id, Some(guard.number)),
                quoted(id),
                guard_key(id, guard.parent),
                guard.form,
                guard.arm,
                guard.line,
                guard.column,
                quoted(&guard.text),
                list(guard.negates.iter().map(|n| format!("{id}/g{n}"))),
            );
        }
        for site in statements {
            record!(
                r#"{{"kind":"site","id":{},"fn":{},"line":{},"col":{},"guard":{}}}"#,
                quoted(&site.key),
                quoted(id),
                site.line,
                site.column,
                guard_key(id, site.guard),
            );
        }
    }
    Ok(out)
}
