//! Unit tests for starting in a folder.
//!
//! Why: this is the first thing a new server owner sees, and it edits a file of
//! theirs.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::server::join::GameMode;

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let call = CALLS.fetch_add(1, Ordering::Relaxed);
        let name = format!("rustmc-launch-{}-{call}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).expect("folder");
        Self(folder)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).expect("write");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("read")
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn settings(text: &str) -> Result<ServerConfig, String> {
    let folder = Folder::new();
    folder.write(PROPERTIES_FILE, text);
    let properties = properties::load(&folder.0.join(PROPERTIES_FILE))?;
    let base = ServerConfig::with_registries("".into(), "".into(), "".into());
    properties::apply(&properties, Path::new("server"), base)
}

#[test]
fn the_first_start_writes_both_files_and_waits_for_the_eula() {
    let folder = Folder::new();
    let start = || prepare(&folder.0, &Options::default()).map(|_| ());
    assert_eq!(start(), Err(Stop::Eula));
    assert!(folder.read(EULA_FILE).contains("eula=false"));
    let written = folder.read(PROPERTIES_FILE);
    assert!(written.contains("server-port=25565\n"));
    assert_eq!(start(), Err(Stop::Eula), "still not agreed");
    assert_eq!(folder.read(PROPERTIES_FILE), written, "left alone");
    folder.write(EULA_FILE, "eula=true\neula=false");
    assert_eq!(start(), Err(Stop::Eula), "the last line counts");
}

#[test]
fn a_panels_short_file_is_completed_and_the_rest_of_it_kept() {
    let folder = Folder::new();
    let path = folder.0.join(PROPERTIES_FILE);
    folder.write(
        PROPERTIES_FILE,
        "# mine\nserver-port=30123\nenable-rcon=true",
    );
    properties::load(&path).expect("load");
    let text = folder.read(PROPERTIES_FILE);
    assert!(text.starts_with("# mine\nserver-port=30123\nenable-rcon=true\n"));
    assert!(text.contains("\nmax-players=20\n"));
    assert_eq!(text.matches("server-port").count(), 1);
}

#[test]
fn settings_mean_what_they_mean_to_the_official_server() {
    let config = settings(
        "server-ip=127.0.0.1\nserver-port : 1234\nonline-mode=false\ngamemode=creative\n\
         level-name=my world\nlevel-seed=-5\nmotd=\\u00A7cHi\\: 1\\=1\nmax-players=3\n\
         network-compression-threshold=-1\nview-distance=32\n",
    )
    .expect("settings");
    assert_eq!(config.address.to_string(), "127.0.0.1:1234");
    assert!(!config.online_mode);
    assert_eq!(config.game_mode, GameMode::Creative);
    assert_eq!(config.world_dir, Path::new("server").join("my world"));
    assert_eq!(config.seed, -5);
    assert_eq!(config.motd, "§cHi: 1=1");
    assert_eq!((config.max_players, config.view_distance), (3, 32));
    assert_eq!(config.compression_threshold, None);
    // The example of Java's documentation of String.hashCode: s[0]*31^(n-1)...
    let word = settings("level-seed=abc").expect("settings");
    assert_eq!(
        word.seed,
        i64::from(('a' as i32 * 31 + 'b' as i32) * 31 + 'c' as i32)
    );
    let random = || settings("level-seed=").expect("settings").seed;
    assert_ne!(random(), random());
}

#[test]
fn a_wrong_setting_is_named() {
    for (line, key) in [
        ("server-port=99999", "server-port"),
        ("online-mode=maybe", "online-mode"),
        ("view-distance=1", "view-distance"),
        ("server-ip=example", "server-ip"),
        ("gamemode=hard", "gamemode"),
        ("level-name=", "level-name"),
    ] {
        let error = settings(line).expect_err(line);
        assert!(error.starts_with(key), "{error}");
    }
}

#[test]
fn the_command_line_takes_the_official_options() {
    let parse = |args: &[&str]| {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        Options::parse(&args)
    };
    assert_eq!(parse(&[]), Ok(Options::default()));
    assert_eq!(parse(&["nogui"]), Ok(Options::default()));
    let port = Options { port: Some(25570) };
    assert_eq!(parse(&["--port", "25570", "nogui"]), Ok(port));
    assert!(parse(&["--port"]).is_err());
    assert!(parse(&["-Xmx4G"]).expect_err("java").contains("Java"));
    assert!(parse(&["--what"]).is_err());
}

#[test]
fn one_setting_is_written_back_and_the_rest_of_the_file_kept() {
    let folder = Folder::new();
    let path = folder.0.join(PROPERTIES_FILE);
    folder.write(
        PROPERTIES_FILE,
        "# mine\r\nwhite-list = false\nmotd=A\\=B\n#white-list=keep\nwhite-list:false",
    );
    properties::set_value(&path, "white-list", "true").expect("set");
    assert_eq!(
        folder.read(PROPERTIES_FILE),
        "# mine\r\nwhite-list=true\nmotd=A\\=B\n#white-list=keep\nwhite-list=true\n"
    );
    let read = properties::load(&path).expect("load");
    assert_eq!(properties::value(&read, "white-list"), "true");
    assert_eq!(properties::value(&read, "motd"), "A=B");

    // A missing key is added; a missing file is created.
    properties::set_value(&path, "enable-rcon", "false").expect("add");
    assert!(
        folder
            .read(PROPERTIES_FILE)
            .ends_with("\nenable-rcon=false\n")
    );
    let fresh = folder.0.join("fresh.properties");
    properties::set_value(&fresh, "motd", " a=b:c#d\\e").expect("new file");
    let text = folder.read("fresh.properties");
    assert!(text.ends_with("motd=\\ a\\=b\\:c\\#d\\\\e\n"), "{text}");
    assert_eq!(
        properties::value(&properties::parse(text.as_bytes()), "motd"),
        " a=b:c#d\\e"
    );
    assert!(
        settings("white-list=true\n")
            .expect("settings")
            .properties_file
            .is_some()
    );
}

#[test]
fn writing_a_setting_keeps_bytes_that_are_not_utf_8() {
    let folder = Folder::new();
    let path = folder.0.join(PROPERTIES_FILE);
    // A MOTD saved as Latin-1, as Java servers did before 1.20.
    fs::write(&path, b"motd=\xe9 \xa7a!\nwhite-list=false\nlast=\xff").expect("write");
    properties::set_value(&path, "white-list", "true").expect("set");
    assert_eq!(
        fs::read(&path).expect("read"),
        b"motd=\xe9 \xa7a!\nwhite-list=true\nlast=\xff"
    );
}

#[test]
fn a_value_can_go_on_in_the_next_line() {
    let file = b"motd=two \\\r\n   lines\n# no \\\nwhite-list=\\\n  false\npath=C:\\\\\nlast=end\\";
    let read = properties::parse(file);
    assert_eq!(properties::value(&read, "motd"), "two lines");
    assert_eq!(properties::value(&read, "white-list"), "false");
    assert_eq!(properties::value(&read, "path"), "C:\\");
    assert_eq!(properties::value(&read, "last"), "end");

    // Both lines of the old value go.
    let folder = Folder::new();
    let path = folder.0.join(PROPERTIES_FILE);
    fs::write(&path, file).expect("write");
    properties::set_value(&path, "white-list", "true").expect("set");
    let text = folder.read(PROPERTIES_FILE);
    assert!(text.contains("# no \\\nwhite-list=true\npath="), "{text}");
}
