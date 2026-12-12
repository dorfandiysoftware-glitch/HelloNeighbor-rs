use hn_pak::Pak;
use std::fs::File;
use std::io::BufReader;
use std::path::{Component, Path, PathBuf};

fn usage() -> ! {
    eprintln!("usage:\n  hn-pak info <file.pak>\n  hn-pak list <file.pak> [prefix]\n  hn-pak extract <file.pak> <name-in-pak> <output-file>\n  hn-pak extract-all <file.pak> <prefix> <output-dir>");
    std::process::exit(2)
}

/// Joins `name` under `dir`, refusing anything that would leave `dir` (.. or absolute parts).
fn safe_join(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    for c in Path::new(name).components() {
        match c {
            Component::Normal(x) => p.push(x),
            _ => return None,
        }
    }
    Some(p)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 2 { usage() }
    let open = |p: &str| -> Pak<BufReader<File>> {
        let f = File::open(p).unwrap_or_else(|e| { eprintln!("{p}: {e}"); std::process::exit(1) });
        Pak::open(BufReader::new(f)).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) })
    };
    match (a[0].as_str(), a.len()) {
        ("info", 2) => {
            let p = open(&a[1]);
            let enc = p.entries.iter().filter(|e| e.encrypted).count();
            let comp = p.entries.iter().filter(|e| e.compression != 0).count();
            println!("version {} mount {:?} files {} encrypted {} compressed {}", p.version, p.mount_point, p.entries.len(), enc, comp);
        }
        ("list", 2) | ("list", 3) => {
            let p = open(&a[1]);
            let pre = a.get(2).map(String::as_str).unwrap_or("");
            for e in p.entries.iter().filter(|e| e.name.starts_with(pre)) {
                println!("{}\t{}", e.size, e.name);
            }
        }
        ("extract", 4) => {
            let mut p = open(&a[1]);
            let data = p.read(&a[2]).unwrap_or_else(|e| { eprintln!("{e}"); std::process::exit(1) });
            std::fs::write(&a[3], data).unwrap_or_else(|e| { eprintln!("{}: {e}", a[3]); std::process::exit(1) });
        }
        ("extract-all", 4) => {
            let mut p = open(&a[1]);
            let names: Vec<String> = p.entries.iter().filter(|e| e.name.starts_with(&a[2])).map(|e| e.name.clone()).collect();
            let out = Path::new(&a[3]);
            let (mut ok, mut bad) = (0, 0);
            for n in names {
                let Some(dest) = safe_join(out, &n) else { eprintln!("skip unsafe name {n}"); bad += 1; continue };
                match p.read(&n) {
                    Ok(d) => {
                        if let Some(par) = dest.parent() { let _ = std::fs::create_dir_all(par); }
                        match std::fs::write(&dest, d) { Ok(()) => ok += 1, Err(e) => { eprintln!("{n}: {e}"); bad += 1 } }
                    }
                    Err(e) => { eprintln!("{e}"); bad += 1 }
                }
            }
            println!("extracted {ok}, failed {bad}");
        }
        _ => usage(),
    }
}
