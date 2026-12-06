use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Target {
    Path(String),
    Url(String),
    Shell(String),
}

impl Target {
    pub fn parse(s: &str) -> Self {
        let s = s.to_string();
        if s.contains("://") {
            Self::Url(s)
        } else if s.starts_with("shell:") {
            Self::Shell(s)
        } else {
            Self::Path(s)
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Path(s) | Self::Url(s) | Self::Shell(s) => s,
        }
    }

    // Windows paths ignore case.
    pub fn same_as(&self, other: &Target) -> bool {
        self.as_str().to_lowercase() == other.as_str().to_lowercase()
    }
}

impl From<String> for Target {
    fn from(s: String) -> Self {
        Self::parse(&s)
    }
}

impl From<Target> for String {
    fn from(target: Target) -> Self {
        match target {
            Target::Path(s) | Target::Url(s) | Target::Shell(s) => s,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_is_a_path_unless_it_is_a_url_or_a_shell_item() {
        let apps = r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        let drive = r"C:\Windows\notepad.exe";
        let unc = r"\\server\share\tool.lnk";
        let path = |text: &str| Target::Path(text.to_string());
        let url = |text: &str| Target::Url(text.to_string());
        let shell = |text: &str| Target::Shell(text.to_string());
        for (text, expected) in [
            (drive, path(drive)),
            (unc, path(unc)),
            ("https://github.com", url("https://github.com")),
            (apps, shell(apps)),
        ] {
            let target = Target::parse(text);
            assert_eq!(target, expected);
            assert_eq!(target.as_str(), text);
        }
    }

    #[test]
    fn targets_match_ignoring_case() {
        let a = Target::parse(r"C:\Tools\A.exe");
        assert!(a.same_as(&Target::parse(r"c:\tools\a.EXE")));
        assert!(!a.same_as(&Target::parse(r"C:\Tools\B.exe")));
    }

    #[test]
    fn a_target_is_a_plain_string_in_the_file() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Row {
            target: Target,
        }
        let row = Row {
            target: Target::parse("https://github.com"),
        };
        let text = toml::to_string(&row).unwrap();
        assert_eq!(text, "target = \"https://github.com\"\n");
        assert_eq!(toml::from_str::<Row>(&text).unwrap(), row);
    }
}
