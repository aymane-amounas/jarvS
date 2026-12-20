use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use clap::{Parser, Subcommand};
use jarvs_core::agent::{Agent, Budget, Outcome};
use jarvs_core::config::{Config, DEFAULT_ENDPOINT, Paths, check_workspace};
use jarvs_core::ollama::Ollama;
use jarvs_core::render::{quoted, safe};
use jarvs_core::store::{self, Run, Store};
use jarvs_core::workspace::Workspace;
use jarvs_core::{Error, Result, err};

#[derive(Parser)]
#[command(
    name = "jarvs",
    version = version(),
    about = "A local model proposes file changes. You approve the exact diff."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Choose the folder and the local model.
    Init {
        /// Folder the model may read and propose changes to (default: here).
        dir: Option<PathBuf>,
        /// Name of a model already in Ollama.
        #[arg(long)]
        model: Option<String>,
        /// Ollama address on this machine.
        #[arg(long, default_value = DEFAULT_ENDPOINT)]
        endpoint: String,
    },
    /// Check the setup and the stored records.
    Doctor,
    /// Give the model a task.
    Run {
        task: String,
        /// Seconds before the task is stopped.
        #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u64).range(1..=86_400))]
        timeout: u64,
    },
    /// Show a run, including the full diff of its proposal.
    Show { id: String },
    /// Apply a pending proposal exactly as shown.
    Approve {
        id: String,
        /// Required without a terminal: the digest printed by `show`.
        #[arg(long)]
        digest: Option<String>,
    },
    /// Discard a pending proposal.
    Reject { id: String },
    /// List past runs.
    History,
    /// Delete stored runs.
    Forget {
        id: Option<String>,
        #[arg(long, conflicts_with = "id")]
        all: bool,
    },
    /// Manage local models.
    Model {
        #[command(subcommand)]
        action: ModelCommand,
    },
}

#[derive(Subcommand)]
enum ModelCommand {
    /// Models stored on this machine.
    List,
    /// Download a model (often several gigabytes).
    Pull {
        name: String,
        /// Do not ask first.
        #[arg(long)]
        yes: bool,
    },
}

/// Release builds set `JARVS_COMMIT` so a binary can be traced to its source.
fn version() -> &'static str {
    match option_env!("JARVS_COMMIT") {
        Some(commit) => {
            Box::leak(format!("{} ({commit})", env!("CARGO_PKG_VERSION")).into_boxed_str())
        }
        None => env!("CARGO_PKG_VERSION"),
    }
}

/// Set by Ctrl-C / SIGTERM. A second signal exits immediately.
static STOP: AtomicBool = AtomicBool::new(false);
/// Set while blocked on something that cannot watch `STOP`.
static EXIT_ON_SIGNAL: AtomicBool = AtomicBool::new(false);

fn main() -> ExitCode {
    // `jarvs history | head` closes our output early; that is not a crash.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if panic.to_string().contains("Broken pipe") {
            std::process::exit(0);
        }
        report(panic);
    }));
    let cli = Cli::parse();
    let _ = ctrlc::set_handler(|| {
        if STOP.swap(true, Ordering::SeqCst) || EXIT_ON_SIGNAL.load(Ordering::SeqCst) {
            std::process::exit(130);
        }
        eprintln!("\nstopping... (press Ctrl-C again to force)");
    });
    match dispatch(cli.command) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("error: {}", safe(&e.0));
            ExitCode::from(if STOP.load(Ordering::SeqCst) { 130 } else { 1 })
        }
    }
}

/// The diff goes to stdout, so it must be on screen before anyone is asked.
fn terminal() -> bool {
    std::io::stdin().is_terminal()
        && std::io::stdout().is_terminal()
        && std::io::stderr().is_terminal()
}

enum Decision {
    Apply,
    Reject,
    Later,
}

/// Approving takes the start of the digest, which nothing typed before the
/// diff appeared can contain. Anything unclear leaves the proposal pending.
fn decide(digest: &str) -> Result<Decision> {
    let code = &digest[..4];
    std::io::stdout().flush()?;
    EXIT_ON_SIGNAL.store(true, Ordering::SeqCst);
    let answer = ask(&format!(
        "Type {code} to apply exactly this, n to reject, Enter to decide later: "
    ));
    EXIT_ON_SIGNAL.store(false, Ordering::SeqCst);
    Ok(match answer?.as_str() {
        _ if STOP.load(Ordering::SeqCst) => Decision::Later,
        a if a == code => Decision::Apply,
        "n" | "no" => Decision::Reject,
        _ => Decision::Later,
    })
}

fn ask(question: &str) -> Result<String> {
    eprint!("{question}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn yes(question: &str) -> Result<bool> {
    let answer = ask(&format!("{question} [y/N] "))?;
    Ok(!STOP.load(Ordering::SeqCst) && matches!(answer.as_str(), "y" | "Y" | "yes"))
}

fn open_store(paths: &Paths) -> Result<Store> {
    let mut store = Store::open(&paths.data_dir)?;
    let retention = Config::load(paths).map_or(0, |c| c.retention_days);
    store.recover(retention)?;
    Ok(store)
}

fn dispatch(command: Command) -> Result<u8> {
    let paths = Paths::discover()?;
    match command {
        Command::Init {
            dir,
            model,
            endpoint,
        } => init(&paths, dir, model, endpoint),
        Command::Doctor => doctor(&paths),
        Command::Run { task, timeout } => run(&paths, &task, timeout),
        Command::Show { id } => {
            let store = open_store(&paths)?;
            show(&store, &store.run(&id)?)?;
            Ok(0)
        }
        Command::Approve { id, digest } => approve(&paths, &id, digest),
        Command::Reject { id } => {
            let mut store = open_store(&paths)?;
            let run = store.run(&id)?;
            store.transition(
                &run.id,
                store::PENDING,
                store::REJECTED,
                serde_json::json!({}),
            )?;
            println!("rejected {}; nothing was changed", run.id);
            Ok(0)
        }
        Command::History => {
            let runs = open_store(&paths)?.runs()?;
            if runs.is_empty() {
                println!("no runs yet");
            }
            for run in runs {
                let task: String = run.task.chars().take(70).collect();
                println!(
                    "{}  {:<17} {}",
                    run.id,
                    run.state,
                    safe(&task.replace('\n', " "))
                );
            }
            Ok(0)
        }
        Command::Forget { id, all } => {
            let mut store = open_store(&paths)?;
            let ids = match (id, all) {
                (Some(id), _) => vec![store.run(&id)?.id],
                (None, true) => store.runs()?.into_iter().map(|r| r.id).collect(),
                (None, false) => return err("give a run id or --all"),
            };
            for id in &ids {
                store.forget(id)?;
            }
            println!("deleted {} run(s)", ids.len());
            Ok(0)
        }
        Command::Model { action } => {
            let endpoint = Config::load(&paths).map_or(DEFAULT_ENDPOINT.into(), |c| c.endpoint);
            let ollama = Ollama::new(&endpoint)?;
            match action {
                ModelCommand::List => {
                    for name in ollama.local_models()? {
                        println!("{}", safe(&name));
                    }
                }
                ModelCommand::Pull { name, yes: skip } => pull(&ollama, &name, skip)?,
            }
            Ok(0)
        }
    }
}

fn pull(ollama: &Ollama, name: &str, skip: bool) -> Result<()> {
    if !skip {
        if !terminal() {
            return err("pass --yes to download without a terminal");
        }
        if !yes(&format!(
            "Download {name}? Models are usually 2-20 GB and need about as much free memory to run."
        ))? {
            return err("not downloaded");
        }
    }
    let mut last = String::new();
    EXIT_ON_SIGNAL.store(true, Ordering::SeqCst);
    ollama.pull(name, |status, done, total| {
        let line = match (done.saturating_mul(100)).checked_div(total) {
            Some(percent) => format!("{status}: {percent}% of {:.1} GB", total as f64 / 1e9),
            None => status.to_string(),
        };
        if line != last {
            eprintln!("{}", safe(&line));
            last = line;
        }
    })
}

fn init(
    paths: &Paths,
    dir: Option<PathBuf>,
    model: Option<String>,
    endpoint: String,
) -> Result<u8> {
    let dir = match dir {
        Some(dir) => dir,
        None => std::env::current_dir()?,
    };
    std::fs::create_dir_all(&paths.config_dir)?;
    std::fs::create_dir_all(&paths.data_dir)?;
    let workspace = check_workspace(&dir, paths)?;
    let ollama = Ollama::new(&endpoint)?;
    let models = ollama.local_models()?;
    if models.is_empty() {
        return err("Ollama has no local model. Get one with `jarvs model pull qwen2.5-coder:7b`");
    }
    let model = match model {
        Some(model) => model,
        None if terminal() => {
            eprintln!("Local models. A model needs roughly its file size in free memory:");
            for (i, name) in models.iter().enumerate() {
                eprintln!("  {}. {}", i + 1, safe(name));
            }
            let choice = ask("Number: ")?;
            choice
                .parse::<usize>()
                .ok()
                .and_then(|n| models.get(n.checked_sub(1)?))
                .cloned()
                .ok_or_else(|| Error("no model chosen".into()))?
        }
        None => return err(format!("pass --model; local models: {}", models.join(", "))),
    };
    ollama.check_model(&model)?;
    let config = Config {
        workspace: workspace.clone(),
        model,
        endpoint,
        retention_days: 30,
    };
    config.save(paths)?;
    println!("workspace: {}", safe(&workspace.display().to_string()));
    println!("model:     {}", safe(&config.model));
    println!("Try:       jarvs run \"What is in this folder?\"");
    Ok(0)
}

fn doctor(paths: &Paths) -> Result<u8> {
    let mut bad = 0;
    let mut report = |name: &str, result: Result<String>| match result {
        Ok(detail) => println!("ok    {name}: {}", safe(&detail)),
        Err(e) => {
            bad = 1;
            println!("FAIL  {name}: {}", safe(&e.0));
        }
    };
    println!("jarvs {}", env!("CARGO_PKG_VERSION"));
    let config = Config::load(paths);
    report(
        "config",
        config
            .as_ref()
            .map(|_| paths.config_file().display().to_string())
            .map_err(|e| Error(e.0.clone())),
    );
    if let Ok(config) = &config {
        report(
            "workspace",
            Workspace::open(&config.workspace)
                .and_then(|w| w.list(""))
                .map(|_| config.workspace.display().to_string()),
        );
        report(
            "model",
            Ollama::new(&config.endpoint)
                .and_then(|o| o.check_model(&config.model))
                .map(|()| format!("{} at {}", config.model, config.endpoint)),
        );
    }
    report(
        "records",
        open_store(paths).and_then(|s| match s.verify()? {
            damaged if damaged.is_empty() => Ok(paths.data_dir.display().to_string()),
            damaged => err(format!("event chain broken for: {}", damaged.join(", "))),
        }),
    );
    Ok(bad)
}

fn run(paths: &Paths, task: &str, timeout: u64) -> Result<u8> {
    let config = Config::load(paths)?;
    let ollama = Ollama::new(&config.endpoint)?;
    ollama.check_model(&config.model)?;
    let root = check_workspace(&config.workspace, paths)?;
    let workspace = Workspace::open(&root)?;
    let mut store = open_store(paths)?;
    let root_text = root
        .to_str()
        .ok_or_else(|| Error("the workspace path is not valid Unicode".into()))?;
    let (id, lock) = store.start(task, &config.model, root_text)?;
    eprintln!("run {id} in {}", safe(&root.display().to_string()));
    let agent = Agent {
        ollama: &ollama,
        model: &config.model,
        workspace: &workspace,
        budget: Budget {
            time: std::time::Duration::from_secs(timeout),
            ..Budget::default()
        },
        cancel: &STOP,
    };
    let outcome = agent.run(&mut store, &id, task, &mut |step| {
        eprintln!("  {}", safe(step));
    })?;
    drop(lock);
    match outcome {
        Outcome::Answered(text) => {
            println!("{}", quoted(&text));
            Ok(0)
        }
        Outcome::Proposed(_) => {
            let run = store.run(&id)?;
            show_proposal(&run, Path::new(&run.workspace));
            if terminal() {
                match decide(&run.digest)? {
                    Decision::Apply => return apply(&mut store, &run.id, &run.digest),
                    Decision::Reject => {
                        store.transition(
                            &id,
                            store::PENDING,
                            store::REJECTED,
                            serde_json::json!({}),
                        )?;
                        println!("rejected; nothing was changed");
                        return Ok(0);
                    }
                    Decision::Later => {}
                }
            }
            println!(
                "\nNothing changed yet. To apply: jarvs approve {id} --digest {}",
                run.digest
            );
            Ok(2)
        }
    }
}

fn show_proposal(run: &Run, workspace: &Path) {
    let Some(proposal) = &run.proposal else {
        return;
    };
    println!(
        "\nProposal {} for {}",
        run.id,
        safe(&workspace.display().to_string())
    );
    if !proposal.summary.is_empty() {
        println!(
            "Model's note (unverified, not part of the diff):\n{}",
            quoted(&proposal.summary)
        );
    }
    println!("\n{}", proposal.render());
    println!("{} file(s). digest {}", proposal.changes.len(), run.digest);
}

fn show(store: &Store, run: &Run) -> Result<()> {
    println!("run:       {}", run.id);
    println!("state:     {}", run.state);
    println!("model:     {}", safe(&run.model));
    println!("workspace: {}", safe(&run.workspace));
    println!("task:\n{}", quoted(&run.task));
    if run.proposal.is_some() {
        show_proposal(run, Path::new(&run.workspace));
    } else if !run.answer.is_empty() {
        println!("\n{}", quoted(&run.answer));
    }
    println!("\nevents:");
    for event in store.events(&run.id)? {
        println!("  {}  {:<17} {}", event.ts, event.kind, safe(&event.data));
    }
    Ok(())
}

fn apply(store: &mut Store, id: &str, digest: &str) -> Result<u8> {
    let (state, lines) = store.approve(id, digest)?;
    for line in lines {
        println!("{}", safe(&line));
    }
    println!("{state}");
    Ok(if state == store::APPLIED { 0 } else { 1 })
}

fn approve(paths: &Paths, id: &str, digest: Option<String>) -> Result<u8> {
    let mut store = open_store(paths)?;
    let run = store.run(id)?;
    if run.state != store::PENDING {
        return err(format!("run {} is {}, not pending", run.id, run.state));
    }
    let digest = match digest {
        Some(digest) => digest,
        None if terminal() => {
            show_proposal(&run, Path::new(&run.workspace));
            match decide(&run.digest)? {
                Decision::Apply => run.digest.clone(),
                _ => return err("not applied; it is still pending"),
            }
        }
        None => return err("without a terminal, pass --digest from `jarvs show`"),
    };
    apply(&mut store, &run.id, &digest)
}
