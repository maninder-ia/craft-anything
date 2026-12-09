//! Web apps: a site with a backend, rebuilt as a front end, an API and a database. Studied like
//! a website (in Deep mode, with the recording of its traffic), but built as a running service
//! rather than a folder of static files.
//!
//! Only the build is checked so far: the app isn't started and isn't compared with the original
//! yet, and every check result says so.

use super::*;

pub struct WebAppKind;

impl WebAppKind {
    pub const ID: &'static str = "webapp";
    /// The stack used when the person names none.
    pub const DEFAULT_STACK: &'static str = "React + NestJS + Postgres";
}

/// Words that ask for the application behind a site, not only its pages. Matched on the
/// request's words ([`DetectCx::words`]), so "full-stack" and "back-end" read as two words.
const ASKED_BY: &[&str] = &[" web app", " webapp", " full stack", " fullstack", " backend", " back end", " frontend and back", " front end and back"];

/// "No backend", "without a backend": the person asks for the pages alone.
const DECLINED_BY: &[&str] =
    &[" no backend", " no back end", " without backend", " without a backend", " without back end", " without a back end", " without the backend"];

/// Said with every check result until the build is started and compared (rule: partial
/// behaviour is never presented as success).
pub const NOT_RUN_YET: &str = "Only the build was checked: the app wasn't started, and its screens and API weren't compared with the original yet.";

/// What the builder is told on top of the stack's steps.
const CONTRACT: &str = "This is a web app, not a set of pages: build its front end, its API and its database so that what a person does is stored and read back, not replayed. \
Work in this order: (1) the data model, as a schema with checked-in migrations; (2) the API, one route per operation the original showed, with the same method, path, parameters and response shape; (3) the front end, calling your own API; (4) a seed script; (5) sign-in. \
Learn the API from the recording when capture/ has one: web_openapi_export turns it into an OpenAPI description (shapes only), and web_recording_show lists what was asked and answered. What the recording doesn't show isn't known: don't invent rules for it.";

const DATA_RULES: &str = "Seed data must be made up: never copy names, email addresses, phone numbers, ids or any other recorded value into seeds, fixtures, tests or code. \
Give the app its own accounts (hashed passwords, never plain ones), with one seeded demo account per role you saw, and write their sign-in details in app/README.md. \
Put anything that calls another company's service (payments, email, SMS, maps) behind an interface with a stub that does nothing outside this computer.";

const GAPS: &str = "Write app/GAPS.md and keep it current, with three lists: what you built; what you saw in the original but stubbed or left out, and why; and what you couldn't see at all (rules that never ran, other roles, background jobs). \
Write app/README.md saying how to run it from nothing: what to install, the environment variables (also in app/.env.example), and the commands that start the database, migrate, seed, build and start it.";

impl TargetKind for WebAppKind {
    fn id(&self) -> &'static str {
        Self::ID
    }

    fn words(&self) -> KindWords {
        KindWords {
            button: "Open the app",
            icon: "server",
            ready: "Your web app is built",
            change_hint: "Ask for a change, e.g. \"add a search box to the list\" or \"let admins delete records\"",
        }
    }

    /// A site wins as a web app when the request asks for its backend, or when the project is
    /// already built with a stack that runs as a service (so a later "make the header blue"
    /// doesn't turn it back into a static site). Without a site, "a web app" stays an app, as before.
    fn detect(&self, cx: &DetectCx) -> Option<u32> {
        let served = stacks::get(cx.stack).is_some_and(|s| s.server);
        match cx.target {
            TargetRef::Website { .. } if served || asks_for_backend(cx) => Some(120),
            TargetRef::None if served => Some(40),
            _ => None,
        }
    }

    fn default_stack(&self, _cx: &DetectCx) -> &'static str {
        Self::DEFAULT_STACK
    }

    fn deep_only(&self) -> Option<&'static str> {
        Some("Rebuilding a web app with its backend reads the original's network traffic, which Clean room doesn't allow.")
    }

    fn goal(&self) -> &'static str {
        "a web app with a working front end, API and database that looks and behaves like the original"
    }

    fn self_screenshots(&self) -> bool {
        false
    }

    fn brief_sections(&self, cx: &BriefCx) -> Vec<String> {
        if cx.ws.manifest.own_project() {
            return Vec::new();
        }
        let mut out = vec![CONTRACT.to_string(), DATA_RULES.to_string(), GAPS.to_string()];
        match website::routes(cx.ws) {
            Ok(routes) if !routes.is_empty() => {
                let list = routes.iter().map(|r| format!("{} (capture/routes/{}/)", r.path, r.slug)).collect::<Vec<_>>().join(", ");
                out.push(format!(
                    "The app has more screens, captured the same way: {list}. Rebuild each at the same path, with the same navigation between them."
                ));
            }
            Ok(_) => {}
            Err(e) => out.push(e.for_people()),
        }
        out.push(format!("{NOT_RUN_YET} So start it yourself before you reply, sign in with a seeded account and try each screen."));
        out
    }

    fn checks(&self, _ws: &Workspace) -> Vec<Box<dyn Check>> {
        vec![Box::new(WebAppBuildCheck)]
    }
}

fn asks_for_backend(cx: &DetectCx) -> bool {
    ASKED_BY.iter().any(|p| cx.words.contains(p)) && !DECLINED_BY.iter().any(|p| cx.words.contains(p))
}

/// The project's build, with what it doesn't prove said in the result.
pub struct WebAppBuildCheck;

impl Check for WebAppBuildCheck {
    fn id(&self) -> &'static str {
        CheckResult::BUILD
    }

    fn run(&self, cx: &mut CheckCx) -> Result<CheckResult, ToolError> {
        let mut r = BuildCheck.run(cx)?;
        r.note = if r.note.is_empty() { NOT_RUN_YET.to_string() } else { format!("{} {NOT_RUN_YET}", r.note) };
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> TargetRef {
        TargetRef::Website { url: "https://app.example.com".into() }
    }

    fn kind_of(request: &str, target: &TargetRef, stack: &str) -> &'static str {
        KindRegistry::built_in().detect(request, target, stack).map(|k| k.id()).unwrap_or_default()
    }

    #[test]
    fn a_site_asked_for_with_its_backend_is_a_web_app() {
        for request in ["Recreate this web app", "Rebuild it full-stack", "Clone the site with its back-end", "Recreate this webapp in NestJS"] {
            assert_eq!(kind_of(request, &site(), ""), WebAppKind::ID, "{request}");
        }
        // The pages alone stay a website, also when the request says so in as many words.
        for request in ["Recreate this website", "Clone the landing page, no backend", "Rebuild the site without a back-end"] {
            assert_eq!(kind_of(request, &site(), ""), WebsiteKind::ID, "{request}");
        }
    }

    #[test]
    fn a_web_app_with_no_site_to_study_is_still_an_app() {
        assert_eq!(kind_of("A web app for notes", &TargetRef::None, ""), AppKind::ID);
    }

    #[test]
    fn a_project_built_as_a_service_stays_a_web_app_whatever_is_asked_next() {
        assert_eq!(kind_of("Make the header blue", &site(), WebAppKind::DEFAULT_STACK), WebAppKind::ID);
        assert_eq!(kind_of("Add a contact form", &TargetRef::None, WebAppKind::DEFAULT_STACK), WebAppKind::ID);
    }

    #[test]
    fn the_default_stack_runs_as_a_service_and_is_chosen_for_a_new_web_app() {
        let stack = stacks::get(WebAppKind::DEFAULT_STACK).expect("the default stack is in stacks.toml");
        assert!(stack.server && !stack.site);
        let (kind, chosen) = KindRegistry::built_in().choose("Recreate this web app", &site(), true).unwrap();
        assert_eq!((kind.id(), chosen), (WebAppKind::ID, WebAppKind::DEFAULT_STACK));
        // A stack the person names wins over the kind's.
        let (kind, chosen) = KindRegistry::built_in().choose("Recreate this web app in Next.js", &site(), true).unwrap();
        assert_eq!(kind.id(), WebAppKind::ID);
        assert_ne!(chosen, WebAppKind::DEFAULT_STACK);
    }

    #[test]
    fn a_clean_room_run_of_a_web_app_stops_with_how_to_go_on() {
        let stop = super::super::super::deep_only_stop;
        let e = stop(&WebAppKind, false).unwrap_err();
        assert!(e.message.contains("Clean room") && e.remediation.unwrap_or_default().contains("Deep mode"));
        assert!(stop(&WebAppKind, true).is_ok() && stop(&WebsiteKind, false).is_ok());
    }

    #[test]
    fn only_the_web_app_kind_needs_deep_mode() {
        let kinds = KindRegistry::built_in();
        for id in kinds.ids() {
            assert_eq!(kinds.get(id).unwrap().deep_only().is_some(), id == WebAppKind::ID, "{id}");
        }
    }
}
