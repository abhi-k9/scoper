//! Compile once per snapshot. Neovim's '?' consumes one byte; positive ranges
//! consume a Unicode scalar, and a successful negated class consumes one byte.
#[derive(Debug)]
pub(crate) enum GlobError {
    Syntax(&'static str),
    Limit,
}

impl From<&'static str> for GlobError {
    fn from(message: &'static str) -> Self {
        Self::Syntax(message)
    }
}

impl From<GlobError> for String {
    fn from(error: GlobError) -> Self {
        match error {
            GlobError::Syntax(s) => s.to_owned(),
            GlobError::Limit => "glob compilation budget exceeded".into(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Glob(Vec<Vec<Segment>>);

#[derive(Debug)]
enum Segment {
    Recursive,
    Pattern(Vec<Token>),
}

#[derive(Debug)]
enum Token {
    Star,
    One,
    Literal(Vec<u8>),
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
}

impl Token {
    fn consume(&self, bytes: &[u8]) -> Option<usize> {
        match self {
            Self::Star => unreachable!(),
            Self::One => (!bytes.is_empty()).then_some(1),
            Self::Literal(lit) => bytes.starts_with(lit).then_some(lit.len()),
            Self::Class { negated, ranges } => {
                let first = *bytes.first()?;
                let width = match first {
                    0..=127 => 1,
                    192..=223 => 2,
                    224..=239 => 3,
                    240..=244 => 4,
                    _ => 0,
                };
                let scalar = std::str::from_utf8(bytes.get(..width).unwrap_or_default())
                    .ok()
                    .and_then(|text| text.chars().next());
                let inside =
                    scalar.is_some_and(|c| ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi));
                if *negated {
                    (!inside).then_some(1)
                } else {
                    inside.then_some(width)
                }
            }
        }
    }
}

fn alternatives(pattern: &str, budget: &mut usize) -> Result<Vec<String>, GlobError> {
    // Iteratively expand bounded brace groups. Preserve escapes and class contents.
    *budget = budget.checked_sub(pattern.len()).ok_or(GlobError::Limit)?;
    let mut todo = vec![pattern.to_owned()];
    let mut out = Vec::new();
    let mut allocated = pattern.len();
    while let Some(p) = todo.pop() {
        let mut open = None;
        let mut commas = Vec::new();
        let mut depth = 0;
        let mut in_class = false;
        let mut escaped = false;
        let mut expanded = false;
        for (i, ch) in p.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if in_class {
                if ch == ']' {
                    in_class = false;
                }
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '[' => in_class = true,
                '{' => {
                    if depth == 0 {
                        open = Some(i);
                    }
                    depth += 1;
                }
                ',' if depth == 1 => commas.push(i),
                '}' => {
                    if depth == 0 {
                        return Err("unmatched closing brace".into());
                    }
                    depth -= 1;
                    if depth == 0 {
                        if commas.is_empty() {
                            return Err("brace group requires alternatives".into());
                        }
                        let start = open.unwrap();
                        let mut branch = start + 1;
                        for end in commas.iter().copied().chain(Some(i)) {
                            let size = start + end - branch + p.len() - i - 1;
                            *budget = budget.checked_sub(size).ok_or(GlobError::Limit)?;
                            allocated += size;
                            if todo.len() + out.len() >= 256 || allocated > 1024 * 1024 {
                                return Err(GlobError::Limit);
                            }
                            todo.push(format!("{}{}{}", &p[..start], &p[branch..end], &p[i + 1..]));
                            branch = end + 1;
                        }
                        expanded = true;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !expanded {
            if depth != 0 {
                return Err("unclosed brace".into());
            }
            out.push(p);
        }
    }
    Ok(out)
}

fn parse_segment(s: &str) -> Result<Segment, GlobError> {
    if s == "**" {
        return Ok(Segment::Recursive);
    }
    let mut chars = s.chars().peekable();
    let mut tokens = Vec::new();
    let mut literal = String::new();
    while let Some(c) = chars.next() {
        if matches!(c, '?' | '*' | '[') && !literal.is_empty() {
            tokens.push(Token::Literal(std::mem::take(&mut literal).into_bytes()));
        }
        match c {
            '?' => tokens.push(Token::One),
            '*' => {
                if chars.peek() == Some(&'*') {
                    return Err("** must be a complete segment".into());
                }
                tokens.push(Token::Star);
            }
            '[' => {
                let negated = chars.next_if_eq(&'!').is_some();
                let mut items = Vec::new();
                loop {
                    match chars.next() {
                        Some(']') => break,
                        Some(item) => items.push(item),
                        None => return Err("unclosed character class".into()),
                    }
                }
                if items.is_empty() {
                    literal.push_str(if negated { "[!]" } else { "[]" });
                } else {
                    let mut ranges = Vec::new();
                    let mut i = 0;
                    while i < items.len() {
                        let lo = items[i];
                        if items.get(i + 1) == Some(&'-') && i + 2 < items.len() {
                            let hi = items[i + 2];
                            if lo > hi {
                                return Err("reversed character range".into());
                            }
                            ranges.push((lo, hi));
                            i += 3;
                        } else {
                            ranges.push((lo, lo));
                            i += 1;
                        }
                    }
                    tokens.push(Token::Class { negated, ranges });
                }
            }
            ']' => return Err("unmatched closing bracket".into()),
            '\\' => literal.push(chars.next().ok_or("trailing escape")?),
            _ => literal.push(c),
        }
    }
    if !literal.is_empty() {
        tokens.push(Token::Literal(literal.into_bytes()));
    }
    Ok(Segment::Pattern(tokens))
}

fn segment_matches(tokens: &[Token], bytes: &[u8]) -> bool {
    let (mut t, mut b) = (0, 0);
    let mut retry = None;
    loop {
        if t == tokens.len() && b == bytes.len() {
            return true;
        }
        match tokens.get(t) {
            Some(Token::Star) => {
                t += 1;
                retry = Some((t, b));
            }
            Some(tok) if let Some(n) = tok.consume(&bytes[b..]) => {
                t += 1;
                b += n;
            }
            _ => match retry {
                Some((next, consumed)) if consumed < bytes.len() => {
                    t = next;
                    b = consumed + 1;
                    retry = Some((t, b));
                }
                _ => return false,
            },
        }
    }
}

fn branch_matches(branch: &[Segment], parts: &[&[u8]]) -> bool {
    let (mut p, mut i) = (0, 0);
    let mut retry = None;
    loop {
        if p == branch.len() && i == parts.len() {
            return true;
        }
        match branch.get(p) {
            Some(Segment::Recursive) => {
                if p + 1 == branch.len() {
                    return i < parts.len();
                }
                p += 1;
                retry = Some((p, i));
            }
            Some(Segment::Pattern(tokens))
                if i < parts.len() && segment_matches(tokens, parts[i]) =>
            {
                p += 1;
                i += 1;
            }
            _ => match retry {
                Some((next, consumed)) if consumed < parts.len() => {
                    p = next;
                    i = consumed + 1;
                    retry = Some((p, i));
                }
                _ => return false,
            },
        }
    }
}

impl Glob {
    pub(crate) fn new(pattern: &str, budget: &mut usize) -> Result<Self, GlobError> {
        let mut branches = Vec::new();
        for p in alternatives(pattern, budget)? {
            let mut segments = Vec::new();
            let mut start = 0;
            let mut in_class = false;
            let mut escaped = false;
            for (i, c) in p.char_indices() {
                if in_class {
                    if c == ']' {
                        in_class = false;
                    }
                    continue;
                }
                if escaped {
                    escaped = false;
                    continue;
                }
                match c {
                    '\\' => escaped = true,
                    '[' => in_class = true,
                    '/' => {
                        if i == start && i != 0 && !(i == 1 && p.starts_with("//")) {
                            return Err("empty glob segment".into());
                        }
                        segments.push(parse_segment(&p[start..i])?);
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            segments.push(parse_segment(&p[start..])?);
            branches.push(segments);
        }
        Ok(Self(branches))
    }

    pub(crate) fn matches(&self, path: &[u8]) -> bool {
        let parts: Vec<_> = path.split(|b| *b == b'/').collect();
        self.0.iter().any(|branch| branch_matches(branch, &parts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nvim_syntax() {
        for (p, s) in [
            ("[a/b]", "b"),
            ("[]", "[]"),
            ("[!]", "[!]"),
            ("[À-ž].*", "Å.h"),
            ("??", "é"),
            ("src/**/{one,two}.[ch]", "src/one.h"),
            ("a/**", "a/"),
        ] {
            assert!(
                Glob::new(p, &mut (1024 * 1024))
                    .unwrap()
                    .matches(s.as_bytes()),
                "{p} {s}"
            );
        }
        for (p, s) in [("?", "é"), ("[!a]", "é"), ("a/**", "a"), ("a*", "a/b")] {
            assert!(
                !Glob::new(p, &mut (1024 * 1024))
                    .unwrap()
                    .matches(s.as_bytes()),
                "{p} {s}"
            );
        }
        for p in ["a//b", "{one}", "a**b", "[", "c}"] {
            assert!(Glob::new(p, &mut (1024 * 1024)).is_err());
        }
    }
}
