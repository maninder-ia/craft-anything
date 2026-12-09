//! Reference projects: an open-source project the person points at to learn a feature from.
//! `project_reference_add` fetches one at a single commit into the project's `reference-src/`
//! folder, reads its licence and records how the feature may be carried over;
//! `project_references_list` shows what was recorded. Ids follow docs/tool-ids.md.
//!
//! The licence is read by matching well-known wording in its licence files. That is a first look,
//! not legal advice, and every result says which file it came from.

use crate::tool::{Ctx, Effects, Requires, ToolOutput, ToolSpec, Toolset, parse_params, schema_of};
use crate::workspace::{REFERENCE_SRC_DIR, Reference, ReferenceMethod, Workspace};
use craft_anything_evidence::{ErrorCode, ToolError};
use craft_anything_platform::process::Process;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

pub const ADD_TOOL: &str = "project_reference_add";
pub const LIST_TOOL: &str = "project_references_list";

/// How long fetching one reference may take.
const FETCH_TIMEOUT: Duration = Duration::from_secs(600);
/// How much of a licence file is read: the wording that names a licence is at its start.
const MAX_LICENCE_BYTES: u64 = 256 * 1024;
const MAX_REFERENCES: usize = 16;
const NOT_ADVICE: &str =
    "The licence was read by matching well-known wording in the project's own files. Check it yourself before you ship: this is not legal advice.";

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            id: ADD_TOOL,
            title: "Add a reference project",
            summary: "Fetch an open-source project to learn a feature from: a public https git address or a git folder on this computer is cloned at one commit into the project's reference-src/ folder (never into app/), its licence is read from its licence files, and the project records the commit, the licence and how the feature may be carried over. A permissive licence (MIT, Apache-2.0, BSD, ISC) allows adapting its code with its notice kept; a copyleft licence allows that only with licence_compatible set; an unrecognised or missing licence, or one that restricts use, allows a description of the feature only. It runs git and uses the network. The licence is matched from wording, not legal advice.",
            beginner: "Brings in an open-source project you want to borrow a feature from, and checks its licence first.",
            toolset: Toolset::Projects,
            effects: Effects::WRITES_FILESYSTEM.union(Effects::LAUNCHES_PROCESS).union(Effects::ACCESSES_NETWORK),
            requires: Requires::Nothing,
            input_schema: schema_of::<AddParams>,
            run: project_reference_add,
        },
        ToolSpec {
            id: LIST_TOOL,
            title: "List reference projects",
            summary: "The reference projects a project has: where each came from, the commit fetched, the part of it the feature is in, the licence read from it and how the feature may be carried over (adapt, or specification_only).",
            beginner: "Shows the open-source projects you've pointed at.",
            toolset: Toolset::Projects,
            effects: Effects::READ_ONLY,
            requires: Requires::Nothing,
            input_schema: schema_of::<ListParams>,
            run: project_references_list,
        },
    ]
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddParams {
    /// The project's folder.
    pub project: PathBuf,
    /// The reference: an https:// git address, or a folder on this computer that is a git repository.
    pub source: String,
    /// The part of it the feature is in, relative to its top (for example `src/billing`).
    #[serde(default)]
    pub path: Option<String>,
    /// The commit, tag or branch to fetch; the default branch's latest commit if left out.
    #[serde(default)]
    pub revision: Option<String>,
    /// For a copyleft licence only: the person confirms their own project's licence is compatible,
    /// so its code may be adapted. Only the person can say this.
    #[serde(default)]
    pub licence_compatible: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// The project's folder.
    pub project: PathBuf,
}

/// What a licence lets a reader do with the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenceClass {
    /// Code may be reused with its notice kept.
    Permissive,
    /// Code may be reused only under the same licence.
    Copyleft,
    /// Source is published but its use is restricted (not open source).
    Restricted,
}

impl LicenceClass {
    fn id(self) -> &'static str {
        match self {
            LicenceClass::Permissive => "permissive",
            LicenceClass::Copyleft => "copyleft",
            LicenceClass::Restricted => "restricted",
        }
    }
}

/// A licence recognised in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLicence {
    /// Its SPDX id, or the nearest one when the version isn't told apart (`GPL-3.0-or-later`).
    pub spdx: &'static str,
    pub class: LicenceClass,
    /// The file it was read from, relative to the project's top.
    pub file: String,
}

/// Wording that names a licence, most specific first: the Affero and Lesser GPL texts also
/// contain "GNU General Public License".
const WORDING: &[(&str, &str, LicenceClass)] = &[
    ("business source license", "BUSL-1.1", LicenceClass::Restricted),
    ("server side public license", "SSPL-1.0", LicenceClass::Restricted),
    ("elastic license", "Elastic-2.0", LicenceClass::Restricted),
    ("commons clause", "LicenseRef-Commons-Clause", LicenceClass::Restricted),
    ("functional source license", "FSL-1.1-MIT", LicenceClass::Restricted),
    ("gnu affero general public license", "AGPL-3.0-or-later", LicenceClass::Copyleft),
    ("gnu lesser general public license", "LGPL-3.0-or-later", LicenceClass::Copyleft),
    ("gnu library general public license", "LGPL-2.0-or-later", LicenceClass::Copyleft),
    ("gnu general public license", "GPL-3.0-or-later", LicenceClass::Copyleft),
    ("mozilla public license", "MPL-2.0", LicenceClass::Copyleft),
    ("eclipse public license", "EPL-2.0", LicenceClass::Copyleft),
    ("european union public licence", "EUPL-1.2", LicenceClass::Copyleft),
    ("apache license", "Apache-2.0", LicenceClass::Permissive),
    ("permission is hereby granted, free of charge", "MIT", LicenceClass::Permissive),
    ("permission to use, copy, modify, and/or distribute this software for any purpose", "ISC", LicenceClass::Permissive),
    ("redistribution and use in source and binary forms", "BSD-3-Clause", LicenceClass::Permissive),
    ("this is free and unencumbered software released into the public domain", "Unlicense", LicenceClass::Permissive),
];

/// The licence a text is, by its wording. Line breaks and runs of spaces don't matter.
pub fn licence_in(text: &str) -> Option<(&'static str, LicenceClass)> {
    let flat = text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    WORDING.iter().find(|(words, _, _)| flat.contains(words)).map(|(_, spdx, class)| (*spdx, *class))
}

/// A file at a project's top that holds a licence: `LICENSE`, `LICENCE`, `COPYING`, `UNLICENSE`,
/// with any ending (`LICENSE-MIT`, `COPYING.LESSER`, `license.md`).
fn is_licence_file(name: &str) -> bool {
    let n = name.to_lowercase();
    ["license", "licence", "copying", "unlicense"].iter().any(|stem| n.starts_with(stem))
}

/// Every licence recognised in the licence files at `dir`'s top, in file-name order.
pub fn licences_in(dir: &Path) -> Result<Vec<FoundLicence>, ToolError> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| ToolError::io(dir.display(), e))?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_licence_file(n))
        .collect();
    names.sort();
    let mut found = Vec::new();
    for name in names {
        use std::io::Read;
        let path = dir.join(&name);
        let mut bytes = Vec::new();
        std::fs::File::open(&path).and_then(|f| f.take(MAX_LICENCE_BYTES).read_to_end(&mut bytes)).map_err(|e| ToolError::io(path.display(), e))?;
        if let Some((spdx, class)) = licence_in(&String::from_utf8_lossy(&bytes)) {
            found.push(FoundLicence { spdx, class, file: name });
        }
    }
    Ok(found)
}

/// The licence that decides, when a project carries several files: the one that restricts most,
/// since nothing here can tell "either of these" from "both of these".
pub fn deciding(found: &[FoundLicence]) -> Option<&FoundLicence> {
    let rank = |c: LicenceClass| match c {
        LicenceClass::Restricted => 0,
        LicenceClass::Copyleft => 1,
        LicenceClass::Permissive => 2,
    };
    found.iter().min_by_key(|f| rank(f.class))
}

/// How a feature may be carried over, and why, in words for the person.
pub fn method_for(licence: Option<&FoundLicence>, compatible: bool) -> (ReferenceMethod, String) {
    match licence {
        Some(l) if l.class == LicenceClass::Permissive => (
            ReferenceMethod::Adapt,
            format!("{} ({}) is a permissive licence: its code may be adapted, with its licence notice kept and credited in your project.", l.spdx, l.file),
        ),
        Some(l) if l.class == LicenceClass::Copyleft && compatible => (
            ReferenceMethod::Adapt,
            format!("{} ({}) is a copyleft licence, and you confirmed your project's licence is compatible with it: its code may be adapted under that licence's terms.", l.spdx, l.file),
        ),
        Some(l) if l.class == LicenceClass::Copyleft => (
            ReferenceMethod::SpecificationOnly,
            format!(
                "{} ({}) is a copyleft licence: code adapted from it must be released under the same terms. Only a description of the feature is carried over, and no code is copied. If your project's licence is compatible, add it again with licence_compatible.",
                l.spdx, l.file
            ),
        ),
        Some(l) => (
            ReferenceMethod::SpecificationOnly,
            format!("{} ({}) restricts how the code may be used, so it isn't open source: only a description of the feature is carried over, and no code is copied.", l.spdx, l.file),
        ),
        None => (
            ReferenceMethod::SpecificationOnly,
            "No licence was recognised in its licence files, so nothing says its code may be reused: only a description of the feature is carried over, and no code is copied.".to_string(),
        ),
    }
}

/// The folder name for a reference: the last part of its address or path, without `.git`, kept
/// to letters, digits, `-`, `_` and `.`.
pub fn name_of(source: &str) -> String {
    let last = source.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
    let last = last.strip_suffix(".git").unwrap_or(last);
    let name: String = last.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c.to_ascii_lowercase() } else { '-' }).collect();
    let name = name.trim_matches(['-', '.']).to_string();
    if name.is_empty() { "reference".to_string() } else { name }
}

/// Where a reference may come from: a public https address (no sign-in in it) or a git folder
/// on this computer. Anything git would read as an option or another transport is refused.
fn checked_source(source: &str) -> Result<String, ToolError> {
    let s = source.trim();
    let refuse = |why: &str| {
        ToolError::invalid(format!("Can't use {s:?} as a reference: {why}"))
            .with_remediation("Give an https:// git address, or a folder on this computer that is a git repository.")
    };
    if s.is_empty() || s.starts_with('-') {
        return Err(refuse("it isn't an address or a folder."));
    }
    if let Some(rest) = s.strip_prefix("https://") {
        let host = rest.split('/').next().unwrap_or_default();
        if host.is_empty() || host.contains('@') {
            return Err(refuse("an address with a sign-in in it isn't kept in a project."));
        }
        return Ok(s.to_string());
    }
    if s.contains("://") || s.contains("::") {
        return Err(refuse("only https:// addresses are fetched."));
    }
    let path = std::path::absolute(s).map_err(|e| ToolError::io(s, e))?;
    if !path.join(".git").exists() {
        return Err(refuse("that folder isn't a git repository."));
    }
    Ok(path.display().to_string())
}

/// A path inside the reference, as given, if it stays inside.
fn checked_path(path: &str) -> Result<String, ToolError> {
    let p = Path::new(path.trim());
    if p.as_os_str().is_empty() || !p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(ToolError::invalid(format!("{path:?} isn't a path inside the reference."))
            .with_remediation("Give a path relative to its top, such as src/billing."));
    }
    Ok(p.components().filter_map(|c| if let Component::Normal(n) = c { n.to_str() } else { None }).collect::<Vec<_>>().join("/"))
}

fn git(ctx: &Ctx<'_>, dir: &Path) -> Process {
    let cancel = ctx.cancel.clone();
    Process::new("git")
        .cwd(dir)
        // Never wait for a password nobody is there to type.
        .env("GIT_TERMINAL_PROMPT", "0")
        .timeout(FETCH_TIMEOUT)
        .cancel_when(move || cancel.is_cancelled())
        .label("git")
        .remediation("Install git (https://git-scm.com), then try again.")
}

fn open(project: &Path) -> Result<Workspace, ToolError> {
    Workspace::open(project).map_err(|e| {
        ToolError::new(ErrorCode::NotFound, format!("{} isn't a project folder: {}", project.display(), e.message))
            .with_remediation("Pass a folder from project_list (it holds craft.json).")
    })
}

fn shown(r: &Reference) -> Value {
    json!({
        "name": r.name,
        "source": r.source,
        "commit": r.commit,
        "path": r.path,
        "licence": r.licence,
        "licence_file": r.licence_file,
        "method": r.method,
        "folder": format!("{REFERENCE_SRC_DIR}/{}", r.name),
    })
}

fn project_reference_add(ctx: &mut Ctx<'_>, params: Value) -> Result<ToolOutput, ToolError> {
    let p: AddParams = parse_params(params)?;
    // Whether the person's own licence is compatible is theirs to say, not an agent's.
    if p.licence_compatible && matches!(ctx.caller, crate::Caller::Mcp | crate::Caller::Agent) {
        return Err(ToolError::new(
            ErrorCode::NoPermission,
            "Only the person can confirm that their project's licence is compatible with a copyleft reference.",
        )
        .with_remediation(
            "Add the reference without licence_compatible (a description of the feature is then carried over), or ask the person to add it themselves.",
        ));
    }
    let mut ws = open(&p.project)?;
    let source = checked_source(&p.source)?;
    let path = p.path.as_deref().map(checked_path).transpose()?;
    let name = name_of(&source);
    if ws.manifest.references.iter().any(|r| r.name == name) {
        return Err(ToolError::invalid(format!("This project already has a reference called {name}."))
            .with_remediation(format!("{LIST_TOOL} shows it. To fetch it again, delete {REFERENCE_SRC_DIR}/{name} and its entry in craft.json first.")));
    }
    if ws.manifest.references.len() >= MAX_REFERENCES {
        return Err(ToolError::new(ErrorCode::OverLimit, format!("A project keeps at most {MAX_REFERENCES} references.")));
    }
    let home = ws.root.join(REFERENCE_SRC_DIR);
    std::fs::create_dir_all(&home).map_err(|e| ToolError::io(home.display(), e))?;
    let dest = home.join(&name);
    if dest.exists() {
        return Err(ToolError::invalid(format!("{} is already there, but the project has no record of it.", dest.display()))
            .with_remediation("Move or delete that folder, then try again."));
    }
    // A failed fetch leaves nothing behind for the builder to mistake for the reference.
    let fetched = fetch(ctx, &home, &source, &name, p.revision.as_deref()).and_then(|commit| {
        if let Some(inside) = &path
            && !dest.join(inside).exists()
        {
            return Err(ToolError::new(ErrorCode::NotFound, format!("{inside} isn't in {source} at {commit}."))
                .with_remediation("Check the path, or leave it out to use the whole project."));
        }
        Ok(commit)
    });
    let commit = match fetched {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&dest);
            return Err(e);
        }
    };
    let found = licences_in(&dest)?;
    let decides = deciding(&found);
    let (method, why) = method_for(decides, p.licence_compatible);
    let reference = Reference {
        name: name.clone(),
        source: p.source.trim().to_string(),
        commit,
        path,
        licence: decides.map(|l| l.spdx.to_string()),
        licence_file: decides.map(|l| l.file.clone()),
        method,
    };
    ws.manifest.references.push(reference.clone());
    ws.save()?;
    let mut out = shown(&reference);
    out["project"] = json!(ws.root);
    out["licence_class"] = json!(decides.map(|l| l.class.id()));
    out["licences_found"] = json!(found.iter().map(|l| json!({"licence": l.spdx, "file": l.file, "class": l.class.id()})).collect::<Vec<_>>());
    out["why"] = json!(why);
    out["note"] = json!(NOT_ADVICE);
    Ok(ToolOutput::Value(out))
}

/// Clone `source` into `home/name` and leave it at `revision` (or the default branch's latest
/// commit); returns the commit it is at.
fn fetch(ctx: &Ctx<'_>, home: &Path, source: &str, name: &str, revision: Option<&str>) -> Result<String, ToolError> {
    let revision = revision.map(str::trim).filter(|r| !r.is_empty());
    if revision.is_some_and(|r| r.starts_with('-')) {
        return Err(ToolError::invalid("A revision is a commit, a tag or a branch name."));
    }
    // One commit is enough when the latest is wanted; a named revision may be anywhere in history.
    let mut clone = git(ctx, home).args(["clone", "--quiet", "--no-tags"]);
    if revision.is_none() {
        clone = clone.args(["--depth", "1"]);
    }
    clone.args(["--", source, name]).run_checked()?;
    let dest = home.join(name);
    if let Some(r) = revision {
        git(ctx, &dest).args(["checkout", "--quiet", "--detach", r, "--"]).run_checked()?;
    }
    let commit = git(ctx, &dest).args(["rev-parse", "HEAD"]).run_checked()?.stdout_text().trim().to_string();
    if commit.is_empty() {
        return Err(ToolError::new(ErrorCode::Internal, "git didn't say which commit was fetched."));
    }
    Ok(commit)
}

fn project_references_list(_ctx: &mut Ctx<'_>, params: Value) -> Result<ToolOutput, ToolError> {
    let p: ListParams = parse_params(params)?;
    let ws = open(&p.project)?;
    let references: Vec<Value> = ws.manifest.references.iter().map(shown).collect();
    Ok(ToolOutput::Value(json!({"project": ws.root, "references": references, "note": NOT_ADVICE})))
}

#[cfg(test)]
mod tests;
