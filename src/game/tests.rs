use super::*;
use serde_json::json;

#[test]
fn maven_paths() {
    assert_eq!(maven_path("com.mojang:brigadier:1.0.18", None).unwrap(), "com/mojang/brigadier/1.0.18/brigadier-1.0.18.jar");
    assert_eq!(
        maven_path("org.lwjgl:lwjgl:3.3.1", Some("natives-windows")).unwrap(),
        "org/lwjgl/lwjgl/3.3.1/lwjgl-3.3.1-natives-windows.jar"
    );
    assert_eq!(maven_path("a:b:1:c@zip", None).unwrap(), "a/b/1/b-1-c.zip");
    assert_eq!(classifier("org.lwjgl:lwjgl:3.3.3:natives-windows"), Some("natives-windows"));
    assert_eq!(classifier("com.mojang:brigadier:1.3.10"), None);
}

#[test]
fn rules() {
    assert!(rules_allow(&json!({"rules":[{"action":"allow","os":{"name":"windows"}}]})));
    assert!(!rules_allow(&json!({"rules":[{"action":"allow","os":{"name":"osx"}}]})));
    assert!(!rules_allow(&json!({"rules":[{"action":"allow","os":{"arch":"x86"}}]})));
    assert!(!rules_allow(&json!({"rules":[{"action":"allow","features":{"is_demo_user":true}}]})));
    assert!(rules_allow(&json!({})));
    assert_eq!(natives_classifier(&json!({"natives":{"windows":"natives-windows-${arch}"}})).unwrap(), "natives-windows-64");
}

#[test]
fn reads_java_versions() {
    assert_eq!(java_version_of("openjdk version \"1.8.0_402\""), Some(8));
    assert_eq!(java_version_of("java version \"21\" 2023-09-19"), Some(21));
    assert_eq!(java_version_of("openjdk version \"17.0.2\""), Some(17));
    assert_eq!(java_version_of("not java"), None);
    assert_eq!(required_major(None, "26.3"), 25);
}

#[test]
fn log_configs_print_plain_text_without_lookups() {
    let out = readable_log_config("<Console><XMLLayout /></Console><File><LegacyXMLLayout/></File>");
    assert!(!out.contains("XMLLayout") && out.matches("%msg{nolookups}").count() == 2);
}

#[test]
fn java_majors() {
    for (v, major) in [("1.12.2", 8), ("1.16.5", 8), ("1.17", 16), ("1.18.2", 17), ("1.20.4", 17), ("1.20.5", 21), ("1.21", 21)] {
        assert_eq!(required_major(None, v), major, "{v}");
    }
    assert_eq!(required_major(Some(&json!({"javaVersion":{"majorVersion":17}})), "1.12.2"), 17);
}
