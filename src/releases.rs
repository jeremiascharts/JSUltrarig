// What UltraRig's author has published, as GitHub tells it, and the packages of it that are needed.
use crate::{keep, net, store::natural};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
};

const FEED: &str = "https://api.github.com/repos/manuaguirre9/ultrarig/releases?per_page=40";
/// Its answer has 120 KB for six of them.
const MOST: usize = 16 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    name: String,
    url: String,
    size: usize,
    /// In hexadecimal.
    sha256: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    /// `alpha15`
    pub name: String,
    /// All that has to be downloaded.
    pub packages: Vec<Package>,
}

/// `alpha15` for people: `alpha 15`.
pub fn label(name: &str) -> String {
    let name = name.strip_prefix('v').filter(|n| n.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(name);
    let n = name.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    let (word, number) = name.split_at(n);
    if word.is_empty() || !word.ends_with(char::is_alphabetic) { name.into() } else { format!("{word} {number}") }
}

/// Which goes after which: alpha9.1, alpha15, beta1, 1.0. None: it is no version of the one for
/// this pedal (`alpha15-mini`, `cube-u39`).
pub fn order(name: &str) -> Option<(usize, String)> {
    let n = name.find(|c: char| c.is_ascii_digit())?;
    let (word, number) = name.split_at(n);
    let whole = number.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let stage = ["alpha", "beta", "rc", ""].iter().position(|s| *s == word.trim_start_matches('v'));
    whole.then_some((stage?, natural(number)))
}

/// What a release has for this pedal: the packages for Linux (the program) and Android (the
/// editor), which are a tenth of the one for Windows; or else that one, which has it all.
fn packages(release: &Value) -> Option<Vec<Package>> {
    let words = |name: &str| -> Vec<String> {
        let low = name.to_ascii_lowercase();
        low.split(|c: char| !c.is_ascii_alphanumeric()).map(String::from).collect()
    };
    let find = |ends: &[&str], has: &str| {
        let all = release["assets"].as_array()?.iter().filter(|a| {
            let name = a["name"].as_str().unwrap_or_default();
            let words = words(name);
            let others = ["v1", "mini", "blackbox", "cube", "editor", "mac"];
            ends.iter().any(|e| name.to_ascii_lowercase().ends_with(e))
                && words.iter().any(|w| w.starts_with(has))
                && !words.iter().any(|w| others.contains(&&w[..]))
        });
        // (the one that says it is for this board goes before one that doesn't say)
        let a = all.max_by_key(|a| words(a["name"].as_str().unwrap_or_default()).contains(&"v2".into()))?;
        Some(Package {
            name: a["name"].as_str()?.into(),
            url: a["browser_download_url"].as_str()?.into(),
            size: a["size"].as_u64()? as usize,
            sha256: a["digest"].as_str()?.strip_prefix("sha256:")?.to_lowercase(),
        })
    };
    let small = [find(&[".tar.gz", ".tgz"], "linux"), find(&[".apk"], "android")];
    if let [Some(program), Some(editor)] = small {
        return Some(vec![program, editor]);
    }
    Some(vec![find(&[".zip"], "win")?])
}

/// The newest of those in GitHub's answer, which has them in no order to be trusted.
fn newest_of(feed: &Value) -> Option<Release> {
    let all = feed.as_array()?.iter().filter(|r| r["draft"] != true && r["prerelease"] != true);
    let good = all.filter_map(|r| {
        let name = r["tag_name"].as_str()?;
        Some((order(name)?, Release { name: name.into(), packages: packages(r)? }))
    });
    Some(good.max_by(|a, b| a.0.cmp(&b.0))?.1)
}

/// The newest UltraRig for this pedal.
pub fn newest() -> Result<Release, String> {
    let mut text = Vec::new();
    net::get(FEED, &mut |part| {
        text.extend_from_slice(part);
        if text.len() > MOST { Err("GitHub ha contestado algo que no se entiende.".into()) } else { Ok(()) }
    })?;
    let feed = serde_json::from_slice(&text).unwrap_or_default();
    newest_of(&feed).ok_or_else(|| {
        "No se ha encontrado UltraRig para esta pedalera en el GitHub de su autor. Descarga su \
         paquete en ultrarig.app y elige «Instalar desde un archivo»."
            .into()
    })
}

impl Release {
    /// What tells it from another one with the same name: its author has changed files that were
    /// already published.
    pub fn sum(&self) -> String {
        self.packages.iter().map(|p| &p.sha256[..]).collect::<Vec<_>>().join(" ")
    }

    pub fn size(&self) -> usize {
        self.packages.iter().map(|p| p.size).sum()
    }

    /// Its packages, whole and as they were published, in `folder`. `tell`: the bytes so far. An
    /// error of its own ends it.
    pub fn download(
        &self,
        folder: &Path,
        tell: &dyn Fn(usize) -> Result<(), String>,
    ) -> Result<Vec<PathBuf>, String> {
        let mut had = 0;
        let mut paths = Vec::new();
        for p in &self.packages {
            let path = folder.join(p.name.replace(['/', '\\', ':'], "-"));
            let cant = |e: std::io::Error| {
                format!("No se pudo guardar la descarga: {e}. ¿Queda sitio en el disco?")
            };
            let mut file = keep::insist(|| std::fs::File::create(&path)).map_err(cant)?;
            let (mut sum, mut got) = (Sha256::new(), 0);
            net::get(&p.url, &mut |part| {
                got += part.len();
                if got > p.size {
                    return Err(format!("{} no es el que publicó su autor. Vuelve a intentarlo.", p.name));
                }
                sum.update(part);
                file.write_all(part).map_err(cant)?;
                tell(had + got)
            })?;
            if format!("{:x}", sum.finalize()) != p.sha256 {
                return Err(format!("{} ha llegado incompleto. Vuelve a intentarlo.", p.name));
            }
            had += p.size;
            paths.push(path);
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release(tag: &str, names: &[&str]) -> Value {
        let assets: Vec<_> = names
            .iter()
            .map(|n| json!({
                "name": n, "size": 10, "digest": "sha256:AB",
                "browser_download_url": format!("https://github.com/x/{n}"),
            }))
            .collect();
        json!({"tag_name": tag, "draft": false, "prerelease": false, "assets": assets})
    }
    fn names(r: &Release) -> Vec<&str> {
        r.packages.iter().map(|p| &p.name[..]).collect()
    }

    #[test]
    fn the_newest_for_this_pedal_is_the_one_that_is_found() {
        let of = |v: &str| {
            [
                format!("UltraRig-{v}-android.apk"),
                format!("UltraRig-{v}-v1-linux-x64.tar.gz"),
                format!("UltraRig-{v}-v2-linux-x64.tar.gz"),
                format!("UltraRig-{v}-v2-mac.dmg"),
                format!("UltraRig-{v}-v2-win.zip"),
                "UltraRig-Editor-15.0.0-win-setup.exe".into(),
                "SHA256SUMS-linux.txt".into(),
            ]
        };
        let made = |tag: &str| {
            let of = of(tag);
            release(tag, &of.iter().map(|s| &s[..]).collect::<Vec<_>>())
        };
        let mini = release("alpha16-mini", &["UltraRig-alpha16-mini-linux-x64.tar.gz", "UltraRig-alpha16-mini-win.zip"]);
        let mut draft = made("alpha17");
        draft["draft"] = json!(true);
        let feed = json!([made("alpha9.1"), mini, draft, made("alpha15"), made("alpha14.1"), release("cube-u39", &[])]);
        let r = newest_of(&feed).unwrap();
        assert_eq!(r.name, "alpha15");
        assert_eq!(names(&r), ["UltraRig-alpha15-v2-linux-x64.tar.gz", "UltraRig-alpha15-android.apk"]);
        assert_eq!((r.size(), &r.packages[0].sha256[..]), (20, "ab"));
        // without the one for Android, the one for Windows; and one that says no board will do
        let r = newest_of(&json!([release("beta1", &["UltraRig-beta1-v1-win.zip", "UltraRig-beta1-win.zip"])]));
        assert_eq!(names(&r.unwrap()), ["UltraRig-beta1-win.zip"]);
        assert_eq!(newest_of(&json!([release("beta1", &["UltraRig-beta1-v1-win.zip"])])), None);
        assert_eq!(newest_of(&json!({"message": "rate limit"})), None);
    }

    #[test]
    fn versions_have_an_order_and_a_name() {
        let all = ["alpha9.1", "alpha14", "alpha14.1", "alpha15", "beta1", "rc2", "v1.0", "1.0.1", "v2"];
        for w in all.windows(2) {
            assert!(order(w[0]).unwrap() < order(w[1]).unwrap(), "{w:?}");
        }
        for no in ["alpha15-mini", "cube-u39", "alpha", "", "alpha15.", "alpha9-test1", "nightly3"] {
            assert_eq!(order(no), None, "{no}");
        }
        let labels = ["alpha14.1", "1.0", "v1.0", "M6.01", "x"].map(label);
        assert_eq!(labels, ["alpha 14.1", "1.0", "1.0", "M 6.01", "x"]);
    }

    /// `FEED`: GitHub's answer, saved.
    #[test]
    #[ignore = "requiere FEED"]
    fn the_real_answer_is_understood() {
        let text = std::fs::read(std::env::var("FEED").unwrap()).unwrap();
        let r = newest_of(&serde_json::from_slice(&text).unwrap()).unwrap();
        assert_eq!(names(&r), ["UltraRig-alpha15-v2-linux-x64.tar.gz", "UltraRig-alpha15-android.apk"]);
        assert_eq!((r.name.as_str(), r.size()), ("alpha15", 15_997_336 + 4_098_502));
        assert!(r.packages[0].sha256.starts_with("71b2116c500ac227"));
        assert!(r.packages[0].url.starts_with("https://github.com/manuaguirre9/ultrarig/releases/download/alpha15/"));
    }
}
