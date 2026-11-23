//! The useragent gem (0.16.11) as `allow_browser versions: :modern` reads a
//! User-Agent header (ActionController::AllowBrowser::BrowserBlocker), so the
//! Port answers 406 for exactly the browsers Rails does, and 500 for the
//! headers on which the gem raises (vectors/browsers.json).
//!
//! Puma hands header values over as binary strings, so everything here works
//! on bytes: Ruby's `\s` is `[ \t\n\v\f\r]`, `\d` is ASCII, and `downcase`
//! changes ASCII letters only. The gem's `^` and `$` are line anchors; header
//! values hold no line breaks, so they are read as the string's ends.

/// What the browser check does with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    /// The 406 page.
    Blocked,
    /// The gem raises NoMethodError: Rails answers 500.
    Raises,
}

fn ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `String#strip`: whitespace and NUL at both ends.
fn strip(s: &[u8]) -> &[u8] {
    let strippable = |b: &u8| ws(*b) || *b == 0;
    let start = s.iter().position(|b| !strippable(b)).unwrap_or(s.len());
    let end = s.iter().rposition(|b| !strippable(b)).map_or(start, |i| i + 1);
    &s[start..end]
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    find(haystack, needle).is_some()
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_ignore_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

/// `String#split(sep)` with a string separator: trailing empty fields are
/// dropped.
fn split<'a>(s: &'a [u8], sep: &[u8]) -> Vec<&'a [u8]> {
    let mut fields = Vec::new();
    let mut rest = s;
    while let Some(i) = find(rest, sep) {
        fields.push(&rest[..i]);
        rest = &rest[i + sep.len()..];
    }
    fields.push(rest);
    while fields.last().is_some_and(|f| f.is_empty()) {
        fields.pop();
    }
    fields
}

fn join(parts: &[Vec<u8>], sep: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(sep);
        }
        out.extend_from_slice(part);
    }
    out
}

/// One element of a version's `@sequences`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seq {
    /// An integer, as decimal digits without leading zeros.
    Int(Vec<u8>),
    Str(Vec<u8>),
}

fn int(digits: &[u8]) -> Seq {
    let start = digits.iter().position(|&d| d != b'0').unwrap_or(digits.len());
    Seq::Int(if start == digits.len() { b"0".to_vec() } else { digits[start..].to_vec() })
}

/// UserAgent::Version.
#[derive(Debug, Clone)]
pub struct Version {
    text: Vec<u8>,
    blank: bool,
    comparable: bool,
    sequences: Vec<Seq>,
}

impl Version {
    fn new(text: Option<&[u8]>) -> Version {
        let text = text.unwrap_or(b"").to_vec();
        if text.iter().all(|&b| ws(b)) {
            return Version { text, blank: true, comparable: false, sequences: vec![] };
        }
        let leading_digits = text.iter().take_while(|b| b.is_ascii_digit()).count();
        let comparable = leading_digits > 0 && (leading_digits == text.len() || text[leading_digits] == b'.');
        if !comparable {
            let sequences = vec![Seq::Str(text.clone())];
            return Version { text, blank: false, comparable: false, sequences };
        }
        // scan(/\d+|[A-Za-z][0-9A-Za-z-]*$/)
        let mut sequences = Vec::new();
        let mut i = 0;
        while i < text.len() {
            if text[i].is_ascii_digit() {
                let end = i + text[i..].iter().take_while(|b| b.is_ascii_digit()).count();
                sequences.push(int(&text[i..end]));
                i = end;
            } else if text[i].is_ascii_alphabetic() && text[i + 1..].iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
                sequences.push(Seq::Str(text[i..].to_vec()));
                break;
            } else {
                i += 1;
            }
        }
        Version { text, blank: false, comparable: true, sequences }
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    /// `Version#<=>` against another version, as -1, 0 or 1.
    fn cmp(&self, other: &Version) -> i8 {
        if !self.comparable {
            return if self.text == other.text { 0 } else { -1 };
        }
        let zero = Seq::Int(b"0".to_vec());
        for k in 0..6 {
            let a = self.sequences.get(k).unwrap_or(&zero);
            let b = other.sequences.get(k).unwrap_or(&zero);
            match (a, b) {
                (Seq::Str(_), Seq::Int(_)) => return -1,
                (Seq::Int(_), Seq::Str(_)) => return 1,
                _ if a == b => continue,
                (Seq::Int(x), Seq::Int(y)) => return if (x.len(), x) < (y.len(), y) { -1 } else { 1 },
                (Seq::Str(x), Seq::Str(y)) => return if x < y { -1 } else { 1 },
            }
        }
        0
    }

    fn eq_str(&self, s: &str) -> bool {
        self.text == s.as_bytes()
    }
}

/// One `product/version (comment)` of the header.
#[derive(Debug, Clone)]
pub struct Agent {
    product: Vec<u8>,
    version: Version,
    comment: Option<Vec<Vec<u8>>>,
}

/// One match of UserAgent::MATCHER at the start of `s`:
/// `^['"]*([^/\s]+)/?([^\s,]*)(\s\(([^\)]*)\)|,gzip\(gfe\))?`. Returns the
/// agent and the length matched.
fn matcher(s: &[u8]) -> Option<(Agent, usize)> {
    let mut i = s.iter().take_while(|&&b| b == b'\'' || b == b'"').count();
    let product_start = i;
    while i < s.len() && s[i] != b'/' && !ws(s[i]) {
        i += 1;
    }
    if i == product_start {
        return None;
    }
    let product = s[product_start..i].to_vec();
    if s.get(i) == Some(&b'/') {
        i += 1;
    }
    let version_start = i;
    while i < s.len() && !ws(s[i]) && s[i] != b',' {
        i += 1;
    }
    let version = &s[version_start..i];
    let mut comment = None;
    if i + 1 < s.len()
        && ws(s[i])
        && s[i + 1] == b'('
        && let Some(close) = s[i + 2..].iter().position(|&b| b == b')')
    {
        let text = &s[i + 2..i + 2 + close];
        comment = Some(split(text, b"; ").into_iter().map(<[u8]>::to_vec).collect());
        i += 2 + close + 1;
    }
    if comment.is_none() && s[i..].starts_with(b",gzip(gfe)") {
        i += b",gzip(gfe)".len();
    }
    let version = Version::new(if version.is_empty() { None } else { Some(version) });
    Some((Agent { product, version, comment }, i))
}

/// UserAgent.parse.
pub fn parse(header: Option<&[u8]>) -> Vec<Agent> {
    let header = match header {
        Some(h) if !strip(h).is_empty() => h,
        _ => b"Mozilla/4.0 (compatible)",
    };
    let mut agents = Vec::new();
    let mut rest = header;
    while let Some((agent, len)) = matcher(rest) {
        agents.push(agent);
        rest = strip(&rest[len..]);
    }
    agents
}

/// The browser classes, in the order UserAgent::Browsers tries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Edge,
    InternetExplorer,
    Opera,
    WechatBrowser,
    Vivaldi,
    Chrome,
    ITunes,
    PlayStation,
    PodcastAddict,
    Webkit,
    Gecko,
    WindowsMediaPlayer,
    AppleCoreMedia,
    Libavformat,
    Base,
}

struct Raise;

const WEBKIT_BUILDS: &[(&str, &str)] = &[
    ("85.7", "1.0"),
    ("85.8.5", "1.0.3"),
    ("85.8.2", "1.0.3"),
    ("124", "1.2"),
    ("125.2", "1.2.2"),
    ("125.4", "1.2.3"),
    ("125.5.5", "1.2.4"),
    ("125.5.6", "1.2.4"),
    ("125.5.7", "1.2.4"),
    ("312.1.1", "1.3"),
    ("312.1", "1.3"),
    ("312.5", "1.3.1"),
    ("312.5.1", "1.3.1"),
    ("312.5.2", "1.3.1"),
    ("312.8", "1.3.2"),
    ("312.8.1", "1.3.2"),
    ("412", "2.0"),
    ("412.6", "2.0"),
    ("412.6.2", "2.0"),
    ("412.7", "2.0.1"),
    ("416.11", "2.0.2"),
    ("416.12", "2.0.2"),
    ("417.9", "2.0.3"),
    ("418", "2.0.3"),
    ("418.8", "2.0.4"),
    ("418.9", "2.0.4"),
    ("418.9.1", "2.0.4"),
    ("419", "2.0.4"),
    ("425.13", "2.2"),
    ("534.52.7", "5.1.2"),
];

const WINDOWS: &[(&str, &str)] = &[
    ("Windows NT 10.0", "Windows 10"),
    ("Windows NT 6.3", "Windows 8.1"),
    ("Windows NT 6.2", "Windows 8"),
    ("Windows NT 6.1", "Windows 7"),
    ("Windows NT 6.0", "Windows Vista"),
    ("Windows NT 5.2", "Windows XP x64 Edition"),
    ("Windows NT 5.1", "Windows XP"),
    ("Windows NT 5.01", "Windows 2000, Service Pack 1 (SP1)"),
    ("Windows NT 5.0", "Windows 2000"),
    ("Windows NT 4.0", "Windows NT 4.0"),
    ("Windows 98", "Windows 98"),
    ("Windows 95", "Windows 95"),
    ("Windows CE", "Windows CE"),
];

/// `/CPU (?:iPhone |iPod )?OS ([\d_]+) like Mac OS X/`: the version digits.
fn ios_version(s: &[u8]) -> Option<&[u8]> {
    (0..s.len()).find_map(|i| {
        let rest = s[i..].strip_prefix(b"CPU ")?;
        [&b"iPhone OS "[..], b"iPod OS ", b"OS "].iter().find_map(|prefix| {
            let rest = rest.strip_prefix(*prefix)?;
            let n = rest.iter().take_while(|b| b.is_ascii_digit() || **b == b'_').count();
            (n > 0 && rest[n..].starts_with(b" like Mac OS X")).then(|| &rest[..n])
        })
    })
}

/// UserAgent::OperatingSystems.normalize_os.
fn normalize_os(os: Option<&[u8]>) -> Option<Vec<u8>> {
    let os = os?;
    if let Some((_, name)) = WINDOWS.iter().find(|(k, _)| k.as_bytes() == os) {
        return Some(name.as_bytes().to_vec());
    }
    // /(?:Intel|PPC) Mac OS X\s*([0-9_\.]+)?/
    for i in 0..os.len() {
        let rest = os[i..].strip_prefix(b"Intel").or_else(|| os[i..].strip_prefix(b"PPC"));
        if let Some(rest) = rest.and_then(|r| r.strip_prefix(b" Mac OS X")) {
            let spaces = rest.iter().take_while(|b| ws(**b)).count();
            let rest = &rest[spaces..];
            let n = rest.iter().take_while(|b| b.is_ascii_digit() || **b == b'_' || **b == b'.').count();
            let mut out = b"OS X".to_vec();
            if n > 0 {
                out.push(b' ');
                out.extend(rest[..n].iter().map(|&b| if b == b'_' { b'.' } else { b }));
            }
            return Some(out);
        }
    }
    if let Some(v) = ios_version(os) {
        let mut out = b"iOS ".to_vec();
        out.extend(v.iter().map(|&b| if b == b'_' { b'.' } else { b }));
        return Some(out);
    }
    // /CrOS\s([^\s]+)\s(\d+(\.\d+)*)/
    for i in 0..os.len() {
        let Some(rest) = os[i..].strip_prefix(b"CrOS") else { continue };
        if rest.first().is_none_or(|b| !ws(*b)) {
            continue;
        }
        let rest = &rest[1..];
        let n = rest.iter().take_while(|b| !ws(**b)).count();
        if n == 0 || rest.get(n).is_none_or(|b| !ws(*b)) {
            continue;
        }
        let rest = &rest[n + 1..];
        let mut end = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if end == 0 {
            continue;
        }
        while rest.get(end) == Some(&b'.') && rest.get(end + 1).is_some_and(u8::is_ascii_digit) {
            end += 1;
            end += rest[end..].iter().take_while(|b| b.is_ascii_digit()).count();
        }
        let mut out = b"ChromeOS ".to_vec();
        out.extend_from_slice(&rest[..end]);
        return Some(out);
    }
    Some(os.to_vec())
}

/// A parsed header, extended with the browser class that claims it.
pub struct UserAgent {
    agents: Vec<Agent>,
    kind: Kind,
}

impl UserAgent {
    pub fn parse(header: Option<&[u8]>) -> UserAgent {
        let agents = parse(header);
        let mut ua = UserAgent { agents, kind: Kind::Base };
        ua.kind = ua.detect_kind();
        ua
    }

    fn first(&self) -> Option<&Agent> {
        self.agents.first()
    }

    fn last(&self) -> Option<&Agent> {
        self.agents.last()
    }

    /// `detect_product`: the first agent whose product matches, ignoring
    /// ASCII case.
    fn product(&self, name: &str) -> Option<&Agent> {
        self.agents.iter().find(|a| a.product.eq_ignore_ascii_case(name.as_bytes()))
    }

    fn any_product(&self, name: &str) -> bool {
        self.agents.iter().any(|a| a.product == name.as_bytes())
    }

    fn first_version_is(&self, v: &str) -> bool {
        self.first().is_some_and(|a| a.version.eq_str(v))
    }

    fn detect_kind(&self) -> Kind {
        let first = self.first();
        let first_comment = first.and_then(|a| a.comment.as_ref());
        let product_is = |a: Option<&Agent>, p: &str| a.is_some_and(|a| a.product == p.as_bytes());
        if product_is(self.last(), "Edge") {
            return Kind::Edge;
        }
        if let Some(c) = first_comment {
            let msie = c.get(1).is_some_and(|c| contains(c, b"MSIE"));
            let joined = join(c, b"; ");
            // /Trident.+rv:/
            let trident = find(&joined, b"Trident").is_some_and(|i| joined.get(i + 8..).is_some_and(|rest| contains(rest, b"rv:")));
            if msie || trident {
                return Kind::InternetExplorer;
            }
        }
        if product_is(first, "Opera") || product_is(self.last(), "OPR") {
            return Kind::Opera;
        }
        if self.agents.iter().any(|a| contains_ignore_case(&a.product, b"MicroMessenger")) {
            return Kind::WechatBrowser;
        }
        if self.any_product("Vivaldi") {
            return Kind::Vivaldi;
        }
        if self.any_product("Chrome") || self.any_product("CriOS") {
            return Kind::Chrome;
        }
        if self.any_product("iTunes") {
            return Kind::ITunes;
        }
        if let Some(c0) = first_comment.and_then(|c| c.first())
            && [&b"PLAYSTATION 3"[..], b"PlayStation Vita", b"PlayStation 4"].iter().any(|p| contains(c0, p))
        {
            return Kind::PlayStation;
        }
        if self.agents.len() >= 3
            && self.agents[0].product == b"Podcast"
            && self.agents[1].product == b"Addict"
            && self.agents[2].product == b"-"
        {
            return Kind::PodcastAddict;
        }
        if self.agents.iter().any(|a| {
            a.product.eq_ignore_ascii_case(b"AppleWebKit")
                || a.comment.as_ref().is_some_and(|c| c.iter().any(|c| webkit_comment(c).is_some()))
        }) {
            return Kind::Webkit;
        }
        if product_is(first, "Mozilla") {
            return Kind::Gecko;
        }
        let vlc = ["4.1.0.3856", "7.10.0.3059", "7.0.0.1956"].iter().any(|v| self.first_version_is(v));
        if !vlc && ["NSPlayer", "Windows-Media-Player", "WMFSDK"].iter().any(|p| self.any_product(p)) {
            return Kind::WindowsMediaPlayer;
        }
        if self.any_product("AppleCoreMedia") {
            return Kind::AppleCoreMedia;
        }
        if self.any_product("Lavf") || (self.any_product("NSPlayer") && self.first_version_is("4.1.0.3856")) {
            return Kind::Libavformat;
        }
        Kind::Base
    }

    /// `application`: the first agent, or for the WebKit-like classes the
    /// first with a non-empty comment.
    fn application(&self) -> Option<&Agent> {
        match self.kind {
            Kind::Chrome | Kind::Vivaldi | Kind::Webkit | Kind::ITunes | Kind::AppleCoreMedia => {
                self.agents.iter().find(|a| a.comment.as_ref().is_some_and(|c| !c.is_empty()))
            }
            _ => self.first(),
        }
    }

    fn app_comment(&self) -> Option<&Vec<Vec<u8>>> {
        self.application().and_then(|a| a.comment.as_ref())
    }

    /// Webkit#platform.
    fn webkit_platform(&self) -> Option<Vec<u8>> {
        let c = self.app_comment()?;
        let c0 = c.first()?;
        Some(if contains(c0, b"Windows") {
            b"Windows".to_vec()
        } else if c0 == b"BB10" {
            b"BlackBerry".to_vec()
        } else if c.iter().any(|c| contains(c, b"Android")) {
            b"Android".to_vec()
        } else {
            c0.clone()
        })
    }

    /// Webkit#os.
    fn webkit_os(&self) -> Option<Vec<u8>> {
        let c = self.app_comment()?;
        let at = |i: usize| c.get(i).map(Vec::as_slice);
        if at(0).is_some_and(|c0| contains(c0, b"Windows NT")) {
            normalize_os(at(0))
        } else if at(2).is_none() || at(1).is_some_and(|c1| contains(c1, b"Android")) {
            normalize_os(at(1))
        } else if let Some(ios) = c.iter().find(|c| ios_version(c).is_some()) {
            normalize_os(Some(ios))
        } else {
            normalize_os(at(2))
        }
    }

    fn webkit_browser(&self) -> &'static [u8] {
        if self.webkit_os().is_some_and(|os| contains(&os, b"Android")) {
            b"Android"
        } else if self.webkit_platform().as_deref() == Some(b"BlackBerry") {
            b"BlackBerry"
        } else {
            b"Safari"
        }
    }

    fn playstation_os(&self) -> Vec<u8> {
        self.first().and_then(|a| a.comment.as_ref()).map(|c| join(c, b" ")).unwrap_or_default()
    }

    /// The browser's name, or None where the gem has none.
    fn browser(&self) -> Option<Vec<u8>> {
        let name: &[u8] = match self.kind {
            Kind::Edge => b"Edge",
            Kind::InternetExplorer => b"Internet Explorer",
            Kind::Opera => b"Opera",
            Kind::WechatBrowser => b"Wechat Browser",
            Kind::Vivaldi => b"Vivaldi",
            Kind::Chrome => {
                if self.product("Iron").is_some() {
                    b"Iron"
                } else {
                    b"Chrome"
                }
            }
            Kind::ITunes => b"iTunes",
            Kind::PlayStation => {
                let c0 = self.first()?.comment.as_ref()?.first()?;
                if contains(c0, b"PLAYSTATION 3") {
                    b"PS3 Internet Browser"
                } else if self.last().is_some_and(|a| a.product == b"Silk") {
                    b"Silk"
                } else if contains(c0, b"PlayStation 4") {
                    b"PS4 Internet Browser"
                } else {
                    return None;
                }
            }
            Kind::PodcastAddict => b"Podcast Addict",
            Kind::Webkit => self.webkit_browser(),
            Kind::Gecko => {
                return Some(
                    ["PaleMoon", "Firefox", "Camino", "Iceweasel", "Seamonkey"]
                        .into_iter()
                        .find(|name| self.product(name).is_some())
                        .map(|name| name.as_bytes().to_vec())
                        .unwrap_or_else(|| self.first().map(|a| a.product.clone()).unwrap_or_default()),
                );
            }
            Kind::WindowsMediaPlayer => b"Windows Media Player",
            Kind::AppleCoreMedia => b"AppleCoreMedia",
            Kind::Libavformat => b"libavformat",
            Kind::Base => return self.first().map(|a| a.product.clone()),
        };
        Some(name.to_vec())
    }

    /// The browser's version: None for Ruby's nil.
    fn version(&self) -> Result<Option<Version>, Raise> {
        let base = || self.application().map(|a| a.version.clone());
        Ok(match self.kind {
            Kind::Edge | Kind::Vivaldi => self.last().map(|a| a.version.clone()),
            Kind::InternetExplorer => {
                let joined = self.first().and_then(|a| a.comment.as_ref()).map(|c| join(c, b"; ")).unwrap_or_default();
                Some(Version::new(msie_version(&joined)))
            }
            Kind::Opera => {
                let mini = self.first().and_then(|a| a.comment.as_ref()).and_then(|c| c.iter().find(|c| contains(c, b"Opera Mini")));
                if let Some(element) = mini {
                    Some(Version::new(opera_mini_version(element)))
                } else if let Some(v) = self.product("Version") {
                    Some(v.version.clone())
                } else if let Some(v) = self.product("OPR") {
                    Some(v.version.clone())
                } else {
                    base()
                }
            }
            Kind::WechatBrowser => Some(self.product("MicroMessenger").ok_or(Raise)?.version.clone()),
            Kind::Chrome => match self.product("CriOS") {
                Some(crios) => Some(crios.version.clone()),
                None => Some(self.product("Chrome").ok_or(Raise)?.version.clone()),
            },
            Kind::ITunes => Some(self.product("iTunes").ok_or(Raise)?.version.clone()),
            Kind::PlayStation => {
                let os = self.playstation_os();
                let piece = |sep: &[u8]| Some(Version::new(split(&os, sep).last().copied()));
                if self.browser().as_deref() == Some(b"Silk") {
                    self.last().map(|a| a.version.clone())
                } else if contains(&os, b"PLAYSTATION 3") {
                    piece(b"PLAYSTATION 3 ")
                } else if contains(&os, b"PlayStation 4") {
                    piece(b"PlayStation 4 ")
                } else if contains(&os, b"PlayStation Vita") {
                    piece(b"PlayStation Vita ")
                } else {
                    None
                }
            }
            Kind::PodcastAddict => None,
            Kind::Webkit => {
                if let Some(v) = self.product("Version") {
                    Some(v.version.clone())
                } else if let Some(v) = self.webkit_os().as_deref().and_then(ios_in_os).filter(|_| self.webkit_browser() == b"Safari") {
                    Some(Version::new(Some(&v)))
                } else {
                    let build = self.webkit_build().ok_or(Raise)?;
                    let known = WEBKIT_BUILDS.iter().find(|(b, _)| b.as_bytes() == build.text()).map(|(_, v)| v.as_bytes());
                    Some(Version::new(known))
                }
            }
            Kind::Gecko => {
                let name = self.browser().unwrap_or_default();
                let agent = self.agents.iter().find(|a| a.product.eq_ignore_ascii_case(&name)).ok_or(Raise)?;
                if agent.version.blank { base() } else { Some(agent.version.clone()) }
            }
            Kind::Libavformat => {
                if self.product("NSPlayer").is_some() {
                    None
                } else {
                    base()
                }
            }
            Kind::WindowsMediaPlayer | Kind::AppleCoreMedia | Kind::Base => base(),
        })
    }

    /// Webkit#webkit's version: the AppleWebKit product, else a comment
    /// element naming it.
    fn webkit_build(&self) -> Option<Version> {
        if let Some(a) = self.agents.iter().find(|a| a.product.eq_ignore_ascii_case(b"AppleWebKit")) {
            return Some(a.version.clone());
        }
        self.agents.iter().filter_map(|a| a.comment.as_ref()).flatten().find_map(|c| webkit_comment(c)).map(|v| Version::new(Some(v)))
    }

    /// Base#bot?.
    pub fn bot(&self) -> bool {
        let Some(application) = self.application() else { return true };
        self.agents.iter().any(|a| a.comment.as_ref().is_some_and(|c| c.iter().any(|c| contains_ignore_case(c, b"bot"))))
            || self.product("Chrome-Lighthouse").is_some()
            || contains(&application.product, b"bot")
    }

    /// The browser's name and version, as the gem reports them (for tests).
    pub fn describe(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let version = self.version().ok().map(|v| v.map(|v| v.text).unwrap_or_default());
        (self.browser(), version)
    }
}

/// `/(MSIE\s|rv:)([\d\.]+)/`, group 2.
fn msie_version(s: &[u8]) -> Option<&[u8]> {
    (0..s.len()).find_map(|i| {
        let rest = &s[i..];
        let after = if rest.starts_with(b"MSIE") && rest.get(4).is_some_and(|b| ws(*b)) { &rest[5..] } else { rest.strip_prefix(b"rv:")? };
        let n = after.iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        (n > 0).then(|| &after[..n])
    })
}

/// `/Opera Mini\/([\d\.]+)/`, group 1.
fn opera_mini_version(s: &[u8]) -> Option<&[u8]> {
    (0..s.len()).find_map(|i| {
        let after = s[i..].strip_prefix(b"Opera Mini/")?;
        let n = after.iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        (n > 0).then(|| &after[..n])
    })
}

/// `/iOS ([\d\.]+)/` in an OS name, group 1.
fn ios_in_os(os: &[u8]) -> Option<Vec<u8>> {
    (0..os.len()).find_map(|i| {
        let after = os[i..].strip_prefix(b"iOS ")?;
        let n = after.iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
        (n > 0).then(|| after[..n].to_vec())
    })
}

/// `/\A(?<webkit>AppleWebKit)\/(?<version>[\d\.]+)/i`: the version.
fn webkit_comment(c: &[u8]) -> Option<&[u8]> {
    let head = c.get(..12)?;
    if !head.eq_ignore_ascii_case(b"AppleWebKit/") {
        return None;
    }
    let n = c[12..].iter().take_while(|b| b.is_ascii_digit() || **b == b'.').count();
    (n > 0).then(|| &c[12..12 + n])
}

/// `allow_browser versions: :modern`: Safari 17.2, Chrome 120, Firefox 121,
/// Opera 106, no Internet Explorer.
pub fn check_modern(header: Option<&[u8]>) -> Outcome {
    // request.user_agent.present?
    let Some(header) = header.filter(|h| h.iter().any(|&b| !ws(b))) else { return Outcome::Allowed };
    let ua = UserAgent::parse(Some(header));
    let reported = match ua.version() {
        Err(Raise) => return Outcome::Raises,
        Ok(v) => v.is_some_and(|v| v.text.iter().any(|&b| !ws(b))),
    };
    if !reported {
        return Outcome::Allowed;
    }
    let Some(name) = ua.browser() else { return Outcome::Raises };
    let minimum: Option<Option<&str>> = match name.to_ascii_lowercase().as_slice() {
        b"safari" => Some(Some("17.2")),
        b"chrome" => Some(Some("120")),
        b"firefox" => Some(Some("121")),
        b"opera" => Some(Some("106")),
        b"internet explorer" => Some(None),
        _ => None,
    };
    let Some(minimum) = minimum else { return Outcome::Allowed };
    let below = match minimum {
        None => true,
        Some(min) => match ua.version() {
            Ok(Some(v)) => v.cmp(&Version::new(Some(min.as_bytes()))) == -1,
            _ => false,
        },
    };
    if below && !ua.bot() { Outcome::Blocked } else { Outcome::Allowed }
}
