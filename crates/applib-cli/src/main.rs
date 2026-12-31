//! `applib`: the library from the command line, and for the Task Scheduler.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use applib_app::{Error, Kept, Program, Result, adtwrap, search, security, settings, versions};
use applib_core::Library;
use applib_types::flaws::Verdict;
use applib_types::{App, Arch, Kind, Scope, SourceKind, Status, Step, Variant, Wish};
use clap::{Args, Parser, Subcommand};

/// Keeps a library of installers from winget and Chocolatey, and finds newer versions.
#[derive(Parser)]
#[command(name = "applib", version)]
struct Cli {
    /// The library's folder; else the one chosen with `init` or in the window.
    #[arg(long, global = true, value_name = "FOLDER")]
    library: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Make a library in a folder, or choose the one there.
    Init { folder: PathBuf },
    /// Search for applications.
    Search {
        text: String,
        #[arg(long, default_value = "winget")]
        source: SourceKind,
    },
    /// List the versions a source has.
    Versions {
        id: String,
        #[arg(long, default_value = "winget")]
        source: SourceKind,
    },
    /// Download an application and keep it up to date from then on.
    Add {
        id: String,
        #[arg(long, default_value = "winget")]
        source: SourceKind,
        #[command(flatten)]
        wish: WishArgs,
    },
    /// Show what is in the library.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Look for newer versions. Ends with 0 when there are none, 10 when there are, and 1
    /// when an application could not be scanned.
    Scan {
        #[arg(long)]
        json: bool,
    },
    /// Download a version of an application in the library, or every update the last scan
    /// found.
    Download {
        #[arg(required_unless_present = "all_updates")]
        id: Option<String>,
        /// Only needed when the id is in the library from both sources.
        #[arg(long)]
        source: Option<SourceKind>,
        /// Else the newest.
        #[arg(long)]
        version: Option<String>,
        #[arg(long, conflicts_with_all = ["id", "source", "version"])]
        all_updates: bool,
    },
    /// Stop keeping an application up to date. Its files stay.
    Remove {
        id: String,
        #[arg(long)]
        source: Option<SourceKind>,
    },
    /// Check the SHA-256 of every file in the library.
    Verify,
    /// Look for reported security flaws in what is in the library (off unless turned on in
    /// the window's Settings). Ends with 0 when none are known, 10 when there are some, and
    /// 1 when something could not be checked.
    Vulnerabilities {
        /// Else every application.
        id: Option<String>,
        #[arg(long, requires = "id")]
        source: Option<SourceKind>,
        /// What NVD calls it, such as 7-zip:7-zip; can be given more than once. It is kept in
        /// the library.
        #[arg(long, value_name = "VENDOR:PRODUCT", requires = "id")]
        product: Vec<String>,
        /// NVD does not have it, whatever it may look like.
        #[arg(long, requires = "id", conflicts_with = "product")]
        not_in_nvd: bool,
        /// Forget what was chosen, and guess.
        #[arg(long, requires = "id", conflicts_with_all = ["product", "not_in_nvd"])]
        guess: bool,
        #[arg(long)]
        json: bool,
    },
    /// Have adtwrap make a package of a version in the library (off unless turned on in
    /// the window's Settings).
    Adtwrap {
        id: String,
        #[arg(long)]
        source: Option<SourceKind>,
        /// Else the newest in the library.
        #[arg(long)]
        version: Option<String>,
    },
}

/// winget only; a Chocolatey package has one form.
#[derive(Args)]
struct WishArgs {
    /// Else the newest.
    #[arg(long)]
    version: Option<String>,
    /// x64, x86, arm64, arm or neutral.
    #[arg(long)]
    arch: Option<Arch>,
    /// msi, exe, msix, zip or portable; else an MSI when there is one.
    #[arg(long = "type")]
    kind: Option<Kind>,
    /// machine or user.
    #[arg(long)]
    scope: Option<Scope>,
    /// Such as sv-SE.
    #[arg(long)]
    locale: Option<String>,
    /// Leave out what the application needs to be installed first.
    #[arg(long)]
    no_dependencies: bool,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("applib: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(step: Step) {
    use std::io::{IsTerminal, Write};
    let mut err = std::io::stderr().lock();
    // How far a download has come is written over itself, and not at all to a file.
    let _ = match step.part {
        Some(p) if err.is_terminal() => write!(err, "\r  {p}\x1b[K").and_then(|()| err.flush()),
        Some(_) => Ok(()),
        None if err.is_terminal() => writeln!(err, "\r{}\x1b[K", step.text),
        None => writeln!(err, "{}", step.text),
    };
}

fn run(cli: Cli) -> Result<ExitCode> {
    let library = cli.library;
    let open = || -> Result<Program> {
        let chosen = match &library {
            Some(l) => std::path::absolute(l).map_err(|e| Error::Other(e.to_string()))?,
            None => settings::load()?
                .library
                .map(PathBuf::from)
                .ok_or_else(|| {
                    Error::Other("no library is chosen; make one with: applib init <folder>".into())
                })?,
        };
        Program::open(&chosen)
    };
    match cli.command {
        Cmd::Init { folder } => {
            let folder = std::path::absolute(&folder).map_err(|e| Error::Other(e.to_string()))?;
            Library::init(&folder)?;
            let mut s = settings::load()?;
            s.library = Some(folder.display().to_string());
            settings::save(&s)?;
            println!("The library is {}", folder.display());
        }
        Cmd::Search { text, source } => {
            for h in search(source, &text)? {
                println!("{:<45} {:<20} {}", h.id, h.version, h.name);
            }
        }
        Cmd::Versions { id, source } => {
            for v in versions(source, &id)? {
                println!("{v}");
            }
        }
        Cmd::Add { id, source, wish } => {
            let wish = Wish {
                version: wish.version,
                arch: wish.arch,
                kind: wish.kind,
                scope: wish.scope,
                locale: wish.locale,
                dependencies: !wish.no_dependencies,
            };
            kept(&open()?.add(source, &id, &wish, &say)?);
        }
        Cmd::List { json } => {
            let mut view = open()?.view()?;
            if !settings::load()?.vulnerabilities {
                security::without(&mut view);
            }
            if json {
                print_json(&view);
                return Ok(ExitCode::SUCCESS);
            }
            for a in &view.apps {
                println!(
                    "{} {}  ({} {})",
                    a.app.vendor, a.app.name, a.app.source, a.app.id
                );
                for v in &a.variants {
                    let held: Vec<_> = v.held.iter().map(|h| h.media.version.as_str()).collect();
                    let latest = match (v.status, &v.latest) {
                        (Status::Update, Some(l)) => format!(": {l}"),
                        _ => v
                            .reason
                            .as_ref()
                            .map(|r| format!(": {r}"))
                            .unwrap_or_default(),
                    };
                    println!(
                        "  {:<24} {:<30} {}{latest}",
                        v.variant.label(),
                        held.join(", "),
                        v.status.label()
                    );
                }
            }
            tell(&view.problems);
        }
        Cmd::Scan { json } => {
            let program = open()?;
            let scan = program.scan(&say)?;
            if json {
                print_json(&scan);
            }
            tell(&scan.problems);
            let mut code = u8::from(!scan.problems.is_empty());
            for f in &scan.results {
                match f.status {
                    Status::Update if code == 0 => code = 10,
                    Status::Failed | Status::NotFound => code = 1,
                    _ => {}
                }
                if !json && f.status != Status::UpToDate {
                    println!(
                        "{:<40} {:<24} {}{}",
                        f.id,
                        f.variant.label(),
                        f.status.label(),
                        f.reason
                            .as_ref()
                            .or(f.latest.as_ref())
                            .map(|t| format!(": {t}"))
                            .unwrap_or_default()
                    );
                }
            }
            return Ok(ExitCode::from(code));
        }
        Cmd::Download {
            id,
            source,
            version,
            all_updates,
        } => {
            let program = open()?;
            if all_updates {
                let mut failed = false;
                for (app, variant, latest) in program.updates()? {
                    match program.download(&app, &variant, Some(&latest), &say) {
                        Ok(k) => kept(&k),
                        Err(e) => {
                            failed = true;
                            eprintln!("{} {latest}: {e}", app.id);
                        }
                    }
                }
                return Ok(ExitCode::from(u8::from(failed)));
            }
            let app = find(&program, &id.unwrap_or_default(), source)?;
            let mut failed = false;
            for (variant, got) in program.download_each(&app, version.as_deref(), &say) {
                match got {
                    Ok(k) => kept(&k),
                    Err(e) => {
                        failed = true;
                        eprintln!("{} ({}): {e}", app.id, variant.label());
                    }
                }
            }
            return Ok(ExitCode::from(u8::from(failed)));
        }
        Cmd::Remove { id, source } => {
            let program = open()?;
            let app = find(&program, &id, source)?;
            program.library.untrack(app.source, &app.id)?;
            println!(
                "{} is no longer kept up to date; its files are still in {}",
                app.id,
                Path::new(&app.vendor).join(&app.name).display()
            );
        }
        Cmd::Verify => {
            let (count, problems) = open()?.verify(&say)?;
            tell(&problems);
            println!(
                "{count} versions checked; problems found: {}",
                problems.len()
            );
            return Ok(ExitCode::from(u8::from(!problems.is_empty())));
        }
        Cmd::Vulnerabilities {
            id,
            source,
            product,
            not_in_nvd,
            guess,
            json,
        } => {
            if !settings::load()?.vulnerabilities {
                return Err(Error::Other(
                    "looking for security flaws is turned off; turn it on in the window's Settings"
                        .into(),
                ));
            }
            let program = open()?;
            let only = id.map(|id| find(&program, &id, source)).transpose()?;
            if let Some(app) = &only
                && (guess || not_in_nvd || !product.is_empty())
            {
                program.name_products(app, (!guess).then_some(product))?;
            }
            program.check(only.as_ref(), &say)?;
            return flaws(&program, only.as_ref(), json);
        }
        Cmd::Adtwrap {
            id,
            source,
            version,
        } => {
            let set = settings::load()?.adtwrap;
            let program = open()?;
            let app = find(&program, &id, source)?;
            let (folder, media) = program
                .newest_first(&app)?
                .into_iter()
                .find(|(_, m)| version.as_ref().is_none_or(|v| *v == m.version))
                .ok_or_else(|| Error::Other(format!("that version of {id} is not here")))?;
            let made = adtwrap::create_package(&set, &folder, &media)?;
            println!("{}", made.said);
            for l in made.dependencies() {
                println!("{l}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// Shows what is known of the versions kept.
fn flaws(program: &Program, only: Option<&App>, json: bool) -> Result<ExitCode> {
    let mut found = program.library.security()?.unwrap_or_default();
    if let Some(o) = only {
        found.apps.retain(|a| o.is(a.source, &a.id));
    }
    if json {
        print_json(&found);
    }
    let (apps, unread) = program.library.apps()?;
    let (mut flawed, mut unclear) = (false, false);
    if only.is_none() {
        unclear = !unread.is_empty();
        tell(&unread.into_iter().map(|p| p.what).collect::<Vec<_>>());
    }
    for app in apps {
        if only.is_some_and(|o| !o.is(app.source, &app.id)) {
            continue;
        }
        let (mut media, bad) = program.media(&app);
        unclear |= !bad.is_empty();
        tell(&bad.into_iter().map(|p| p.what).collect::<Vec<_>>());
        let Some(mut known) = found.app(&app).cloned() else {
            continue;
        };
        program.put_in_order(&app, &mut media, &mut known);
        let mut versions: Vec<String> = Vec::new();
        for (_, m) in media {
            if !versions.contains(&m.version) {
                versions.push(m.version);
            }
        }
        unclear |= !known.problems.is_empty();
        for v in versions {
            let verdict = known.verdict(&v);
            flawed |= matches!(verdict, Verdict::Flawed { .. });
            if json {
                continue;
            }
            println!("{} {v}: {}", app.name, verdict.label());
            for f in known.of(&v) {
                let mark = match (f.exploited, f.sure) {
                    (true, _) => "  USED IN ATTACKS",
                    (_, false) => "  may apply",
                    _ => "",
                };
                println!("  {:<20} {:<14} {}{mark}", f.id, f.rating(), f.url());
            }
            if let (Verdict::Flawed { .. }, Some(b)) = (&verdict, known.better(&v)) {
                println!("  None are known in {b}");
            }
        }
        if !json {
            for p in &known.problems {
                println!("  {p}");
            }
            if known.products.is_empty() && !known.by_hand && !known.candidates.is_empty() {
                println!("  Choose with --product: {}", known.candidates.join(", "));
            }
        }
    }
    Ok(ExitCode::from(match (flawed, unclear) {
        (true, _) => 10,
        (_, true) => 1,
        _ => 0,
    }))
}

/// The application with this id, from `source` when it is in the library from both.
fn find(program: &Program, id: &str, source: Option<SourceKind>) -> Result<App> {
    if let Some(s) = source {
        return program.app(s, id);
    }
    let mut found: Vec<App> = program.library.apps()?.0;
    found.retain(|a| a.id.eq_ignore_ascii_case(id));
    match found.len() {
        0 => Err(Error::Other(format!("{id} is not in the library"))),
        1 => Ok(found.remove(0)),
        _ => Err(Error::Other(format!(
            "{id} is in the library from both sources; say which with --source"
        ))),
    }
}

fn kept(k: &Kept) {
    let label = |v: &Variant| v.label();
    println!(
        "{} {} ({}) {} {}",
        k.media.name,
        k.media.version,
        label(&k.media.variant),
        if k.already { "was already in" } else { "is in" },
        k.folder.display()
    );
    for n in &k.media.needs_internet {
        println!("  Needs internet: {n}");
    }
    for n in &k.media.notes {
        println!("  {n}");
    }
}

fn tell(problems: &[String]) {
    for p in problems {
        eprintln!("Problem: {p}");
    }
}

fn print_json<T: serde::Serialize>(value: &T) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).expect("serialises")
    );
}
