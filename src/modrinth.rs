//! Modrinth v2 search, install, update and remove.

use crate::data::Instance;
use crate::net::{self, Result};
use serde_json::Value;
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};

const API: &str = "https://api.modrinth.com/v2";

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Mod,
    ResourcePack,
    Shader,
}

impl Kind {
    pub fn project_type(self) -> &'static str {
        match self {
            Kind::Mod => "mod",
            Kind::ResourcePack => "resourcepack",
            Kind::Shader => "shader",
        }
    }
    pub fn dir_name(self) -> &'static str {
        match self {
            Kind::Mod => "mods",
            Kind::ResourcePack => "resourcepacks",
            Kind::Shader => "shaderpacks",
        }
    }
    pub fn dir(self, inst: &Instance) -> PathBuf {
        inst.minecraft_dir().join(self.dir_name())
    }
    fn loader(self, inst: &Instance) -> Option<&'static str> {
        inst.loader.modrinth().filter(|_| self == Kind::Mod)
    }
}

pub struct Hit {
    pub project_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

pub fn search(inst: &Instance, kind: Kind, query: &str) -> Result<Vec<Hit>> {
    let mut facets = vec![vec![format!("project_type:{}", kind.project_type())], vec![format!("versions:{}", inst.mc_version)]];
    if let Some(loader) = kind.loader(inst) {
        facets.push(vec![format!("categories:{loader}")]);
    }
    let facets = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let root = net::get_json(&format!("{API}/search?limit=30&index=relevance&query={}&facets={}", encode(query), encode(&facets)))?;
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    Ok(root["hits"]
        .as_array()
        .ok_or("Unexpected search response")?
        .iter()
        .map(|h| Hit {
            project_id: text(h, "project_id"),
            title: text(h, "title"),
            description: text(h, "description"),
            author: text(h, "author"),
            downloads: h["downloads"].as_u64().unwrap_or(0),
        })
        .collect())
}

/// (file name, url) of the newest version compatible with the instance.
fn latest(inst: &Instance, kind: Kind, project: &str) -> Result<Option<(String, String)>> {
    let mut url = format!("{API}/project/{}/version?game_versions={}", encode(project), encode(&format!("[\"{}\"]", inst.mc_version)));
    if let Some(loader) = kind.loader(inst) {
        url += &format!("&loaders={}", encode(&format!("[\"{loader}\"]")));
    }
    let versions = net::get_json(&url)?;
    let Some(files) = versions[0]["files"].as_array() else { return Ok(None) };
    let file = files.iter().find(|f| f["primary"] == true).or_else(|| files.first());
    Ok(file.and_then(|f| {
        // Keep only the file name so a response can never write outside the folder.
        let name = Path::new(f["filename"].as_str()?).file_name()?.to_string_lossy().into_owned();
        Some((name, f["url"].as_str()?.to_string()))
    }))
}

pub fn install(inst: &Instance, kind: Kind, project: &str) -> Result<String> {
    let (name, url) = latest(inst, kind, project)?.ok_or(format!("No version compatible with {}", inst.mc_version))?;
    net::download(&url, &kind.dir(inst).join(&name), &|_| {})?;
    Ok(format!("Installed: {name}"))
}

pub fn update(inst: &Instance, kind: Kind, file: &Path) -> Result<String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    let hash: String = Sha1::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let current = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let version = net::get_json(&format!("{API}/version_file/{hash}?algorithm=sha1"))?;
    let project = version["project_id"].as_str().ok_or("This file is not on Modrinth")?;
    let Some((name, url)) = latest(inst, kind, project)? else { return Ok(format!("No compatible update: {current}")) };
    if name == current {
        return Ok(format!("Already latest: {current}"));
    }
    // Download first, so a failed update keeps the old file.
    net::download(&url, &kind.dir(inst).join(&name), &|_| {})?;
    std::fs::remove_file(file).map_err(|e| e.to_string())?;
    Ok(format!("Updated from {current}"))
}

pub fn installed(inst: &Instance, kind: Kind) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(kind.dir(inst)) else { return Vec::new() };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar") || x.eq_ignore_ascii_case("zip")))
        .collect();
    out.sort_by_key(|p| p.to_string_lossy().to_lowercase());
    out
}
