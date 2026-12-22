//! Tests of keeping damaged list files.
//!
//! Why: a ban list that is lost lets everybody on it back in.

use super::*;

fn number(entry: &Value) -> Result<u64, &'static str> {
    entry.get("n").and_then(Value::as_u64).ok_or("no number")
}

fn entry(n: u64) -> Value {
    serde_json::json!({ "n": n })
}

struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("rustmc-lists-{tag}-{}-{nanos}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).expect("folder");
        Self(folder)
    }

    fn list(&self) -> PathBuf {
        self.0.join("list.json")
    }

    /// The names of the files in it, sorted.
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .expect("folder")
            .map(|file| file.expect("file").file_name().into_string().expect("name"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_could_not_be_read_is_kept_when_the_list_changes() {
    let folder = Folder::new("kept");
    let path = folder.list();
    // A missing comma, something else than a list, an entry of another kind,
    // text that is not UTF-8, and an entry without its field.
    let damaged: [(&[u8], Option<&[u64]>); 5] = [
        (br#"[{"n":1} {"n":2}]"#, None),
        (b"{}", None),
        (br#"[{"n":1}, 2]"#, None),
        (b"[] \xff", None),
        (br#"[{"n":1}, {"m":2}]"#, Some(&[1])),
    ];
    for (index, (bytes, read)) in damaged.into_iter().enumerate() {
        fs::write(&path, bytes).expect("write");
        assert_eq!(load_list(&path, number).ok().as_deref(), read);
        assert_eq!(folder.names().len(), index + 1, "reading keeps nothing");
        write_list(&path, &[entry(3)], number).expect("change");
        let kept = match index {
            0 => "list.json.damaged".to_owned(),
            _ => format!("list.json.damaged-{}", index + 1),
        };
        assert_eq!(fs::read(folder.0.join(kept)).expect("kept"), bytes);
        assert_eq!(load_list(&path, number).expect("list"), [3]);
    }
}

#[test]
fn a_list_that_was_read_in_full_leaves_no_copy() {
    let folder = Folder::new("whole");
    let path = folder.list();
    write_list(&path, &[entry(1)], number).expect("new file");
    write_list(&path, &[], number).expect("change");
    fs::write(&path, " \n").expect("empty");
    assert!(load_list(&path, number).expect("empty").is_empty());
    write_list(&path, &[entry(2)], number).expect("change of an empty file");
    assert_eq!(folder.names(), ["list.json"]);
}

#[test]
fn a_list_that_cannot_be_read_at_all_is_not_replaced() {
    let folder = Folder::new("unreadable");
    let path = folder.list();
    // Reading a folder fails for every user, also the administrator.
    fs::create_dir(&path).expect("folder in the way");
    assert!(load_list(&path, number).is_err());
    assert!(write_list(&path, &[entry(1)], number).is_err());
    assert_eq!(folder.names(), ["list.json"]);
}

#[cfg(unix)]
#[test]
fn the_copy_is_open_to_the_same_people() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new("rights");
    let path = folder.list();
    fs::write(&path, "[").expect("write");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("rights");
    write_list(&path, &[], number).expect("change");
    let kept = fs::metadata(folder.0.join("list.json.damaged")).expect("kept");
    assert_eq!(kept.permissions().mode() & 0o777, 0o600);
}
