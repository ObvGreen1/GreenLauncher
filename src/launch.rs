//! Building the game command line, running it, and desktop shortcuts.

use crate::data::{self, Account, Instance, Settings};
use crate::game;
use crate::location;
use crate::net::Result;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub enum Event {
    Log(String),
    Status(String),
    Started(String),
    Exited { id: String, name: String, code: i32 },
    Failed { id: String, name: String, error: String },
}

/// Handle to a running game, so the UI can kill it.
pub type ChildSlot = Arc<Mutex<Option<Child>>>;

/// Reads plain strings and rule-gated {"rules":..,"value":..} entries.
fn read_args(list: &Value, out: &mut Vec<String>) {
    for el in list.as_array().into_iter().flatten() {
        if let Some(s) = el.as_str() {
            out.push(s.into());
        } else if game::rules_allow(el) {
            match &el["value"] {
                Value::String(s) => out.push(s.clone()),
                Value::Array(a) => out.extend(a.iter().filter_map(|v| v.as_str().map(str::to_string))),
                _ => {}
            }
        }
    }
}

/// (jvm, game) arguments across the inheritance chain, so loaders keep the vanilla arguments.
pub fn collect_args(chain: &[Value]) -> (Vec<String>, Vec<String>) {
    let (mut jvm, mut game_args) = (Vec::new(), Vec::new());
    for v in chain {
        // Old format: the child's string replaces the parent's.
        if let Some(s) = v["minecraftArguments"].as_str().filter(|s| !s.trim().is_empty()) {
            game_args = s.split_whitespace().map(str::to_string).collect();
        }
        read_args(&v["arguments"]["jvm"], &mut jvm);
        read_args(&v["arguments"]["game"], &mut game_args);
    }
    (jvm, game_args)
}

/// Fills ${placeholders}; drops arguments (and their flag) that stay unknown or empty.
pub fn substitute(args: &[String], vars: &HashMap<&str, String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for arg in args {
        let mut value = arg.clone();
        for (k, v) in vars {
            value = value.replace(&format!("${{{k}}}"), v);
        }
        if value.contains("${") || value.is_empty() {
            if arg.starts_with("${") && out.last().is_some_and(|p| p.starts_with("--")) {
                out.pop();
            }
            continue;
        }
        out.push(value);
    }
    out
}

/// Splits on spaces, keeping "quoted parts" together.
pub fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut current, mut quoted) = (String::new(), false);
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn build_command(inst: &Instance, account: &Account, settings: &Settings, version: &Value, progress: game::Progress) -> Result<(std::path::PathBuf, Vec<String>)> {
    let chain = game::chain(inst, version)?;
    let root = &chain[0];
    let java = game::resolve_java(inst, settings, game::required_major(Some(root), &inst.mc_version), progress)?;
    let classpath = game::classpath(inst, version)?;
    let path = |p: std::path::PathBuf| p.to_string_lossy().into_owned();

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", account.username.clone());
    vars.insert("auth_uuid", account.uuid.clone());
    vars.insert("auth_access_token", "0".into());
    vars.insert("auth_session", "0".into());
    vars.insert("auth_xuid", "0".into());
    vars.insert("clientid", "greenlauncher".into());
    vars.insert("user_type", "offline".into());
    vars.insert("user_properties", "{}".into());
    vars.insert("version_name", version["id"].as_str().unwrap_or_default().into());
    vars.insert("version_type", root["type"].as_str().unwrap_or("release").into());
    vars.insert("game_directory", path(inst.minecraft_dir()));
    vars.insert("assets_root", path(inst.assets_dir()));
    vars.insert("game_assets", path(inst.assets_dir()));
    vars.insert("assets_index_name", root["assetIndex"]["id"].as_str().unwrap_or_default().into());
    vars.insert("launcher_name", "GreenLauncher".into());
    vars.insert("launcher_version", "1.0.0".into());
    vars.insert("classpath", classpath);
    vars.insert("classpath_separator", ";".into());
    vars.insert("library_directory", path(inst.libraries_dir()));
    vars.insert("natives_directory", path(inst.natives_dir()));

    let (mut jvm, game_args) = collect_args(&chain);
    // Versions before 1.13 list no JVM arguments, and loaders on them add none.
    if !jvm.iter().any(|a| a == "${classpath}") {
        jvm.extend(["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"].map(String::from));
    }

    let mut args = vec![format!("-Xmx{}M", settings.memory_mb), format!("-Xms{}M", settings.memory_mb.min(512))];
    args.extend(split_args(&settings.custom_java_args));
    args.push("-Dorg.lwjgl.opengl.Display.allowSoftwareOpenGL=true".into());
    args.extend(substitute(&jvm, &vars));
    args.push(version["mainClass"].as_str().ok_or("Version has no mainClass")?.into());
    args.extend(substitute(&game_args, &vars));
    Ok((java, args))
}

fn forward(stream: impl Read + Send + 'static, send: impl Fn(String) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            send(String::from_utf8_lossy(&line).trim_end().to_string());
            line.clear();
        }
    })
}

/// Downloads what is missing, starts the game and reports until it exits. Run on a worker thread.
pub fn run(mut inst: Instance, account: Account, settings: Settings, slot: ChildSlot, tx: Sender<Event>, repaint: impl Fn() + Clone + Send + Sync + 'static) {
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let emit = {
        let (tx, repaint) = (tx.clone(), repaint.clone());
        move |e: Event| {
            let _ = tx.send(e);
            repaint();
        }
    };
    let sink = {
        let (log, tx, repaint) = (log.clone(), tx.clone(), repaint.clone());
        move |line: String| {
            log.lock().unwrap().push(line.clone());
            let _ = tx.send(Event::Log(line));
            repaint();
        }
    };

    let result = (|| -> Result<i32> {
        sink(format!("[GreenLauncher] Preparing instance: {}", inst.name));
        let last = Mutex::new(Instant::now());
        let step = |what: &'static str| {
            let (last, tx, repaint) = (&last, Mutex::new(tx.clone()), repaint.clone());
            move |p: f32| {
                let mut last = last.lock().unwrap();
                if last.elapsed() > Duration::from_millis(100) {
                    *last = Instant::now();
                    let _ = tx.lock().unwrap().send(Event::Status(format!("Downloading {what}... {:.0}%", p * 100.0)));
                    repaint();
                }
            }
        };
        game::ensure_vanilla(&inst, &step("game"))?;
        let version = game::load_version(&inst, &inst.version_id)?;
        game::ensure_libraries(&inst, &version, &step("libraries"))?;
        game::ensure_assets(&inst, &version, &step("assets"))?;
        let (java, args) = build_command(&inst, &account, &settings, &version, &step("Java"))?;
        sink(format!("{} {}", java.display(), args.join(" ")));

        let mut cmd = Command::new(&java);
        cmd.args(&args).current_dir(inst.minecraft_dir()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = game::hide_window(&mut cmd).spawn().map_err(|e| e.to_string())?;
        let readers = [
            forward(child.stdout.take().unwrap(), sink.clone()),
            forward(child.stderr.take().unwrap(), sink.clone()),
        ];
        *slot.lock().unwrap() = Some(child);
        emit(Event::Started(inst.id.clone()));

        inst.last_played = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let _ = inst.save();
        let base = inst.playtime_seconds;
        let started = Instant::now();
        let mut saved = Instant::now();
        let status = loop {
            if let Some(status) = slot.lock().unwrap().as_mut().unwrap().try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            std::thread::sleep(Duration::from_millis(300));
            if saved.elapsed() > Duration::from_secs(5) {
                saved = Instant::now();
                save_playtime(&mut inst, base + started.elapsed().as_secs());
                repaint();
            }
        };
        for r in readers {
            let _ = r.join();
        }
        save_playtime(&mut inst, base + started.elapsed().as_secs());
        Ok(status.code().unwrap_or(-1))
    })();

    *slot.lock().unwrap() = None;
    match result {
        Ok(code) => {
            sink(format!("[GreenLauncher] Instance '{}' exited with code {code}", inst.name));
            write_log(&inst, &log.lock().unwrap());
            emit(Event::Exited { id: inst.id, name: inst.name, code });
        }
        Err(error) => {
            sink(format!("[GreenLauncher] Launch failed: {error}"));
            write_log(&inst, &log.lock().unwrap());
            emit(Event::Failed { id: inst.id, name: inst.name, error });
        }
    }
}

/// Re-reads the instance first so edits made while the game runs are not overwritten.
fn save_playtime(inst: &mut Instance, seconds: u64) {
    if let Some(mut current) = data::load_instances().into_iter().find(|i| i.id == inst.id) {
        current.playtime_seconds = seconds;
        current.last_played = inst.last_played;
        let _ = current.save();
    }
}

fn write_log(inst: &Instance, lines: &[String]) {
    let dir = data::launcher_dir().join("logs");
    let name: String = inst.name.chars().map(|c| if c.is_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect();
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(format!("{name}-{stamp}.log")), lines.join("\n"));
    }
}

/// Writes a .lnk on the desktop that launches this instance.
pub fn create_shortcut(inst: &Instance) -> Result<()> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let name: String = inst.name.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let quote = |s: &str| s.replace('\'', "''");
    let script = format!(
        "$d=[Environment]::GetFolderPath('Desktop');$p=Join-Path $d '{}.lnk';\
         $s=(New-Object -ComObject WScript.Shell).CreateShortcut($p);$s.TargetPath='{exe}';\
         $s.Arguments='--launch {}';$s.WorkingDirectory='{}';$s.IconLocation='{exe},0';$s.Save();\
         if(-not (Test-Path -LiteralPath $p)){{exit 1}}",
        quote(&name),
        quote(&inst.id),
        quote(&location::default_dir().to_string_lossy()),
        exe = quote(&exe.to_string_lossy()),
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-Command", &script]);
    match game::hide_window(&mut cmd).status() {
        Ok(s) if s.success() => Ok(()),
        _ => Err("Shortcut could not be created".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn loader_keeps_vanilla_arguments() {
        let vanilla = json!({"arguments":{"game":["--username","${auth_player_name}",
            {"rules":[{"action":"allow","os":{"name":"osx"}}],"value":["--macflag"]}]}});
        let fabric = json!({"arguments":{"game":[],"jvm":["-DFabricMcEmu=net.minecraft.client.main.Main"]}});
        let (jvm, game_args) = collect_args(&[vanilla, fabric]);
        assert_eq!(jvm.len(), 1);
        assert_eq!(game_args, ["--username", "${auth_player_name}"]);
    }

    #[test]
    fn substitutes_and_drops_unknown() {
        let vars = HashMap::from([("auth_player_name", "Steve".to_string())]);
        let args = ["--username", "${auth_player_name}", "--x", "${unknown}", "--keep"].map(String::from);
        assert_eq!(substitute(&args, &vars), ["--username", "Steve", "--keep"]);
    }

    #[test]
    fn splits_quoted_args() {
        assert_eq!(split_args(r#" -a  -Dp="C:\my dir" "#), ["-a", r"-Dp=C:\my dir"]);
    }
}
