use super::*;

pub fn latest_fabric() -> Result<String> {
    let list = net::get_json("https://meta.fabricmc.net/v2/versions/loader")?;
    let list = list.as_array().ok_or("Fabric meta returned no loader versions")?;
    list.iter()
        .find(|v| v["stable"] == true)
        .or_else(|| list.first())
        .and_then(|v| v["version"].as_str())
        .map(str::to_string)
        .ok_or("Fabric meta returned no usable loader version".into())
}

/// Installs Fabric and returns the version id to launch.
pub fn install_fabric(inst: &Instance, wanted: &str, progress: Progress) -> Result<String> {
    ensure_vanilla(inst, progress)?;
    let loader = if wanted.trim().is_empty() { latest_fabric()? } else { wanted.trim().to_string() };
    let profile = net::get_json(&format!(
        "https://meta.fabricmc.net/v2/versions/loader/{}/{loader}/profile/json",
        inst.mc_version
    ))?;
    let id = profile["id"].as_str().ok_or("Fabric profile without an id")?.to_string();
    let path = version_json_path(inst, &id);
    fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
    fs::write(&path, profile.to_string()).map_err(err)?;
    ensure_libraries(inst, &profile, progress)?;
    Ok(id)
}

pub fn latest_forge(mc_version: &str) -> Result<String> {
    let xml = net::get_string("https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml")?;
    let prefix = format!("{mc_version}-");
    let versions: Vec<&str> = xml
        .split("<version>")
        .skip(1)
        .filter_map(|s| s.split("</version>").next())
        .filter_map(|v| v.strip_prefix(&prefix))
        .collect();
    // Maven metadata order is not guaranteed, so compare the version numbers.
    let key = |v: &&str| v.split(['.', '-']).map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    versions.into_iter().max_by_key(key).map(str::to_string).ok_or(format!("No Forge version found for {mc_version}"))
}
