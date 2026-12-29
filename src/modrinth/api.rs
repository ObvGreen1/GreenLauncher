use super::*;

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub id: String,
    pub slug: String,
    pub title: String,
    pub icon_url: String,
    pub body: String,
}

pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

pub(crate) fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

/// An empty query lists everything compatible, so there is always something to browse.
pub fn search(target: &Target, kind: Kind, query: &str, sort: &str, offset: usize) -> Result<(Vec<Hit>, usize)> {
    let mut facets = vec![vec![format!("project_type:{}", kind.project_type())], vec![format!("versions:{}", target.mc_version)]];
    if let Some(loader) = target.loader {
        facets.push(vec![format!("categories:{loader}")]);
    }
    let facets = serde_json::to_string(&facets).map_err(|e| e.to_string())?;
    let root = net::get_json(&format!(
        "{API}/search?limit={PAGE_SIZE}&offset={offset}&index={sort}&query={}&facets={}",
        encode(query),
        encode(&facets)
    ))?;
    let hits = root["hits"]
        .as_array()
        .ok_or("Unexpected search response")?
        .iter()
        .map(|h| Hit {
            project_id: text(h, "project_id"),
            title: text(h, "title"),
            description: text(h, "description"),
            author: text(h, "author"),
            downloads: h["downloads"].as_u64().unwrap_or(0),
            icon_url: text(h, "icon_url"),
        })
        .collect();
    Ok((hits, root["total_hits"].as_u64().unwrap_or(0) as usize))
}

pub(crate) fn parse_project(v: &Value) -> Project {
    Project { id: text(v, "id"), slug: text(v, "slug"), title: text(v, "title"), icon_url: text(v, "icon_url"), body: text(v, "body") }
}

pub fn project(id: &str) -> Result<Project> {
    Ok(parse_project(&net::get_json(&format!("{API}/project/{}", encode(id)))?))
}

pub(crate) fn parse_version(v: &Value) -> Option<Version> {
    let files = v["files"].as_array()?;
    let file = files.iter().find(|f| f["primary"] == true).or_else(|| files.first())?;
    // Keep only the file name so a response can never write outside the folder.
    let file_name = Path::new(file["filename"].as_str()?).file_name()?.to_string_lossy().into_owned();
    Some(Version {
        id: text(v, "id"),
        project_id: text(v, "project_id"),
        number: text(v, "version_number"),
        channel: text(v, "version_type"),
        date: text(v, "date_published").chars().take(10).collect(),
        file_name,
        url: file["url"].as_str()?.to_string(),
        sha1: text(&file["hashes"], "sha1"),
        requires: v["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["dependency_type"] == "required")
            .filter_map(|d| d["project_id"].as_str().map(str::to_string))
            .collect(),
    })
}

/// Versions of a project that fit the instance, newest first.
pub fn versions(target: &Target, project: &str) -> Result<Vec<Version>> {
    let mut url = format!(
        "{API}/project/{}/version?game_versions={}",
        encode(project),
        encode(&format!("[\"{}\"]", target.mc_version))
    );
    if let Some(loader) = target.loader {
        url += &format!("&loaders={}", encode(&format!("[\"{loader}\"]")));
    }
    let root = net::get_json(&url)?;
    Ok(root.as_array().ok_or("Unexpected version response")?.iter().filter_map(parse_version).collect())
}

/// Newest release if there is one, otherwise the newest of anything.
pub fn preferred(list: &[Version]) -> Option<&Version> {
    list.iter().find(|v| v.channel == "release").or_else(|| list.first())
}
