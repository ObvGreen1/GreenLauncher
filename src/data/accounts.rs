use super::*;

/// Only offline accounts for now, as in the Java launcher.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Account {
    #[serde(rename = "type")]
    pub kind: String,
    pub username: String,
    pub uuid: String,
}

/// Same value as Java's UUID.nameUUIDFromBytes("OfflinePlayer:<name>"), without dashes.
pub fn offline_uuid(username: &str) -> String {
    let mut hash: [u8; 16] = Md5::digest(format!("OfflinePlayer:{username}").as_bytes()).into();
    hash[6] = (hash[6] & 0x0f) | 0x30;
    hash[8] = (hash[8] & 0x3f) | 0x80;
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn load_accounts() -> Vec<Account> {
    read_json(&launcher_dir().join("accounts.json")).unwrap_or_default()
}

pub fn save_accounts(accounts: &[Account]) -> io::Result<()> {
    write_json(&launcher_dir().join("accounts.json"), &accounts)
}

pub fn add_offline(accounts: &mut Vec<Account>, username: &str) -> Result<(), String> {
    let name = username.trim();
    if name.is_empty() {
        return Err("Username cannot be empty".into());
    }
    if name.chars().count() > 16 {
        return Err("Username must be 16 characters or fewer".into());
    }
    if accounts.iter().any(|a| a.username.eq_ignore_ascii_case(name)) {
        return Ok(());
    }
    accounts.push(Account { kind: "offline".into(), username: name.into(), uuid: offline_uuid(name) });
    save_accounts(accounts).map_err(|e| e.to_string())
}
