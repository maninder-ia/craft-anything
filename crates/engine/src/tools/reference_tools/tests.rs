use super::*;
use crate::workspace::TargetRef;
use crate::{CallOptions, Caller, Engine};

const MIT: &str = "MIT License\n\nCopyright (c) someone\n\nPermission is hereby granted, free of charge, to any person obtaining a copy\nof this software";
const GPL: &str = "                    GNU GENERAL PUBLIC LICENSE\n                       Version 3, 29 June 2007\n";
const AGPL: &str = "GNU AFFERO GENERAL PUBLIC LICENSE\nVersion 3\n\nThis licence builds on the GNU General Public License.";

/// A git repository in `dir` with these files committed, or `None` where git can't run.
fn repo(dir: &Path, files: &[(&str, &str)]) -> Option<()> {
    craft_anything_platform::which("git")?;
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let git = |args: &[&str]| {
        Process::new("git")
            .cwd(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .run_checked()
            .unwrap()
    };
    git(&["init", "--quiet"]);
    git(&["add", "-A"]);
    git(&["commit", "--quiet", "-m", "first"]);
    Some(())
}

fn add(e: &Engine, params: Value) -> Result<Value, ToolError> {
    e.call(ADD_TOOL, params, CallOptions::new(Caller::Cli)).map(|o| o.to_json()["result"].clone())
}

#[test]
fn a_licence_is_told_by_its_wording_whatever_the_line_breaks() {
    assert_eq!(licence_in(MIT), Some(("MIT", LicenceClass::Permissive)));
    assert_eq!(licence_in(GPL).map(|l| l.1), Some(LicenceClass::Copyleft));
    // The Affero text names the plain GPL too: the more specific licence is the answer.
    assert_eq!(licence_in(AGPL).map(|l| l.0), Some("AGPL-3.0-or-later"));
    assert_eq!(licence_in("Apache   License\n  Version 2.0").map(|l| l.1), Some(LicenceClass::Permissive));
    assert_eq!(licence_in("Business Source License 1.1").map(|l| l.1), Some(LicenceClass::Restricted));
    assert_eq!(licence_in("All rights reserved."), None);
}

#[test]
fn the_strictest_licence_found_decides_and_the_method_follows_it() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("LICENSE-MIT"), MIT).unwrap();
    std::fs::write(d.path().join("COPYING"), GPL).unwrap();
    std::fs::write(d.path().join("README.md"), AGPL).unwrap();
    let found = licences_in(d.path()).unwrap();
    assert_eq!(found.iter().map(|f| f.file.as_str()).collect::<Vec<_>>(), ["COPYING", "LICENSE-MIT"], "only licence files are read");
    let decides = deciding(&found).unwrap();
    assert_eq!(decides.class, LicenceClass::Copyleft);
    assert_eq!(method_for(Some(decides), false).0, ReferenceMethod::SpecificationOnly);
    assert_eq!(method_for(Some(decides), true).0, ReferenceMethod::Adapt);
    // Saying "compatible" unlocks copyleft only: nothing unlocks a missing or restricting licence.
    let restricted = FoundLicence { spdx: "BUSL-1.1", class: LicenceClass::Restricted, file: "LICENSE".into() };
    assert_eq!(method_for(Some(&restricted), true).0, ReferenceMethod::SpecificationOnly);
    assert_eq!(method_for(None, true).0, ReferenceMethod::SpecificationOnly);
}

#[test]
fn a_source_git_could_misread_is_refused() {
    for bad in ["", "--upload-pack=x", "ssh://host/repo", "git@host:repo.git", "ext::sh -c x", "https://user:secret@host/repo", "http://host/repo"] {
        assert!(checked_source(bad).is_err(), "{bad:?}");
    }
    assert_eq!(checked_source(" https://github.com/owner/project.git ").unwrap(), "https://github.com/owner/project.git");
    assert_eq!(name_of("https://github.com/owner/My Project.git/"), "my-project");
    for bad in ["../x", "/etc", "a/../../b", ""] {
        assert!(checked_path(bad).is_err(), "{bad:?}");
    }
    assert_eq!(checked_path("./src/billing/").unwrap(), "src/billing");
}

#[test]
fn a_reference_is_fetched_beside_the_app_with_its_commit_and_licence() {
    let d = tempfile::tempdir().unwrap();
    let source = d.path().join("invoicer");
    std::fs::create_dir_all(&source).unwrap();
    let Some(()) = repo(&source, &[("LICENSE", MIT), ("src/billing/recurring.py", "def run(): pass\n")]) else { return };
    let ws = Workspace::create(&d.path().join("projects"), "Mine", "Add recurring invoices", TargetRef::None).unwrap();
    let e = Engine::new(crate::testing::session());
    let r = add(&e, json!({"project": ws.root, "source": source, "path": "src/billing"})).unwrap();
    assert_eq!((r["method"].as_str(), r["licence"].as_str(), r["path"].as_str()), (Some("adapt"), Some("MIT"), Some("src/billing")), "{r}");
    assert!(ws.root.join(REFERENCE_SRC_DIR).join("invoicer/src/billing/recurring.py").is_file());
    assert!(!ws.app_dir().join("invoicer").exists(), "never inside the app");
    let saved = Workspace::open(&ws.root).unwrap().manifest.references;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].commit.len(), 40, "{:?}", saved[0]);
    let listed = e.call(LIST_TOOL, json!({"project": ws.root}), CallOptions::new(Caller::Cli)).unwrap().to_json();
    assert_eq!(listed["result"]["references"][0]["commit"], json!(saved[0].commit));
    // The same reference twice is refused, and the first stays as it was.
    assert!(add(&e, json!({"project": ws.root, "source": source})).is_err());
    assert_eq!(Workspace::open(&ws.root).unwrap().manifest.references, saved);
}

#[test]
fn a_copyleft_reference_is_a_description_only_until_the_person_says_otherwise() {
    let d = tempfile::tempdir().unwrap();
    let (strict, plain) = (d.path().join("strict"), d.path().join("plain"));
    std::fs::create_dir_all(&strict).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    let Some(()) = repo(&strict, &[("COPYING", GPL)]) else { return };
    repo(&plain, &[("README.md", "no licence here")]).unwrap();
    let e = Engine::new(crate::testing::session());
    let one = Workspace::create(&d.path().join("projects"), "One", "x", TargetRef::None).unwrap();
    let r = add(&e, json!({"project": one.root, "source": strict})).unwrap();
    assert_eq!((r["method"].as_str(), r["licence_class"].as_str()), (Some("specification_only"), Some("copyleft")), "{r}");
    let two = Workspace::create(&d.path().join("projects"), "Two", "x", TargetRef::None).unwrap();
    let r = add(&e, json!({"project": two.root, "source": strict, "licence_compatible": true})).unwrap();
    assert_eq!(r["method"], "adapt", "{r}");
    // An agent can't say so for the person.
    for caller in [Caller::Mcp, Caller::Agent] {
        let err = e.call(ADD_TOOL, json!({"project": one.root, "source": plain, "licence_compatible": true}), CallOptions::new(caller)).unwrap_err();
        assert_eq!(err.code, ErrorCode::NoPermission, "{err:?}");
    }
    let r = add(&e, json!({"project": two.root, "source": plain, "licence_compatible": true})).unwrap();
    assert_eq!((r["method"].as_str(), r["licence"].as_str()), (Some("specification_only"), None), "{r}");
}

#[test]
fn a_fetch_that_fails_leaves_nothing_behind() {
    let d = tempfile::tempdir().unwrap();
    let source = d.path().join("lib");
    std::fs::create_dir_all(&source).unwrap();
    let Some(()) = repo(&source, &[("LICENSE", MIT)]) else { return };
    let ws = Workspace::create(&d.path().join("projects"), "Mine", "x", TargetRef::None).unwrap();
    let e = Engine::new(crate::testing::session());
    for params in
        [json!({"project": ws.root, "source": source, "path": "src/missing"}), json!({"project": ws.root, "source": source, "revision": "no-such-branch"})]
    {
        assert!(add(&e, params.clone()).is_err(), "{params}");
        assert!(!ws.root.join(REFERENCE_SRC_DIR).join("lib").exists(), "{params}");
        assert!(Workspace::open(&ws.root).unwrap().manifest.references.is_empty());
    }
}
