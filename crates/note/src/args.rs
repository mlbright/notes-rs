//! The command line: `note [-t TITLE] [-T TAG]... [-p] [--] [TEXT...]` and
//! `note login`, read by hand.

#[derive(Debug, PartialEq)]
pub enum Command {
    Help,
    Login,
    Create(Request),
}

/// What to make: the options, and the words of the text.
#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub pin: bool,
    pub words: Vec<String>,
}

/// Options come first; the first word that is not one starts the text, and
/// `--` ends them. `login` is the command only when it stands alone.
pub fn parse(args: &[String]) -> Result<Command, String> {
    if args == ["login"] {
        return Ok(Command::Login);
    }
    let mut request = Request::default();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut value = |option: &str| match inline.clone() {
            Some(value) => Ok(value),
            None => rest.next().cloned().ok_or_else(|| format!("{option} needs a value")),
        };
        match name {
            "--" => break,
            "-h" | "--help" => return Ok(Command::Help),
            "-t" | "--title" => request.title = Some(value(name)?),
            "-T" | "--tag" => request.tags.push(value(name)?),
            "-p" | "--pin" if inline.is_none() => request.pin = true,
            _ if name.starts_with('-') && name.len() > 1 => return Err(format!("unknown option {arg}")),
            _ => {
                request.words.push(arg.clone());
                break;
            }
        }
    }
    request.words.extend(rest.cloned());
    Ok(Command::Create(request))
}

/// A word as the shell reads it back: bare when that is safe, else quoted.
pub fn quote(word: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_-./:@%+=,".contains(c);
    if !word.is_empty() && word.chars().all(safe) { word.to_string() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        super::parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    fn create(title: Option<&str>, tags: &[&str], pin: bool, words: &[&str]) -> Result<Command, String> {
        Ok(Command::Create(Request {
            title: title.map(str::to_string),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            pin,
            words: words.iter().map(|w| w.to_string()).collect(),
        }))
    }

    #[test]
    fn options_come_before_the_text() {
        assert_eq!(parse(&["buy", "milk"]), create(None, &[], false, &["buy", "milk"]));
        assert_eq!(
            parse(&["-t", "Groceries", "-T", "home", "--tag", "Errands", "-p", "milk", "-p"]),
            create(Some("Groceries"), &["home", "Errands"], true, &["milk", "-p"])
        );
        assert_eq!(parse(&["--title=A = B", "--tag=x", "--pin"]), create(Some("A = B"), &["x"], true, &[]));
        assert_eq!(parse(&["-t", "-starts with a dash", "x"]), create(Some("-starts with a dash"), &[], false, &["x"]));
        assert_eq!(parse(&[]), create(None, &[], false, &[]));
    }

    #[test]
    fn double_dash_ends_the_options() {
        assert_eq!(parse(&["-p", "--", "-t", "is text"]), create(None, &[], true, &["-t", "is text"]));
        assert_eq!(parse(&["--", "login"]), create(None, &[], false, &["login"]));
        assert_eq!(parse(&["-"]), create(None, &[], false, &["-"]));
    }

    #[test]
    fn login_is_the_command_only_alone() {
        assert_eq!(parse(&["login"]), Ok(Command::Login));
        assert_eq!(parse(&["login", "to", "the", "bank"]), create(None, &[], false, &["login", "to", "the", "bank"]));
        assert_eq!(parse(&["-p", "login"]), create(None, &[], true, &["login"]));
    }

    #[test]
    fn help_and_mistakes() {
        assert_eq!(parse(&["-h"]), Ok(Command::Help));
        assert_eq!(parse(&["-p", "--help"]), Ok(Command::Help));
        assert_eq!(parse(&["-x", "text"]), Err("unknown option -x".into()));
        assert_eq!(parse(&["--pin=yes"]), Err("unknown option --pin=yes".into()));
        assert_eq!(parse(&["-t"]), Err("-t needs a value".into()));
        assert_eq!(parse(&["-pt", "x"]), Err("unknown option -pt".into()));
    }

    #[test]
    fn quoting_survives_the_shell() {
        assert_eq!(quote("home"), "home");
        assert_eq!(quote("/home/me/.local/state/note/2026-12-18T134502.md"), "/home/me/.local/state/note/2026-12-18T134502.md");
        assert_eq!(quote("It's mine"), r"'It'\''s mine'");
        assert_eq!(quote(""), "''");
        assert_eq!(quote("$HOME `x`"), "'$HOME `x`'");
    }
}
