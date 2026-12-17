use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub kind: ErrorKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    InvalidKey,
    MissingEquals,
    UnterminatedQuote,
    InvalidEscape(char),
    TrailingCharacters,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: ", self.line)?;
        match self.kind {
            ErrorKind::InvalidKey => f.write_str("invalid key"),
            ErrorKind::MissingEquals => f.write_str("expected `=` after key"),
            ErrorKind::UnterminatedQuote => f.write_str("unterminated quote"),
            ErrorKind::InvalidEscape(c) => write!(f, "invalid escape `\\{c}`"),
            ErrorKind::TrailingCharacters => f.write_str("unexpected characters after value"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parses `.env` source into `(key, value)` pairs (in file order, including duplicates)
pub(crate) fn parse(src: &str) -> Result<Vec<(String, String)>, ParseError> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut parser = Parser {
        src,
        pos: 0,
        line: 1,
    };
    let mut entries = Vec::new();
    while let Some(entry) = parser.next_entry()? {
        entries.push(entry);
    }
    Ok(entries)
}

#[derive(Debug)]
struct Parser<'a> {
    src: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
        }
        Some(b)
    }

    fn skip_blank(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r')) {
            self.pos += 1;
        }
    }

    fn skip_to_newline(&mut self) {
        while !matches!(self.peek(), None | Some(b'\n')) {
            self.pos += 1;
        }
    }

    fn err(&self, kind: ErrorKind) -> ParseError {
        ParseError {
            line: self.line,
            kind,
        }
    }

    fn next_entry(&mut self) -> Result<Option<(String, String)>, ParseError> {
        loop {
            self.skip_blank();
            match self.peek() {
                None => return Ok(None),
                Some(b'\n') => _ = self.bump(),
                Some(b'#') => self.skip_to_newline(),
                Some(_) => break,
            }
        }

        let key = self.key()?;
        self.skip_blank();
        if self.peek() != Some(b'=') {
            return Err(self.err(ErrorKind::MissingEquals));
        }
        self.bump();
        self.skip_blank();

        let value = match self.peek() {
            Some(b'\'') => self.single_quoted()?,
            Some(b'"') => self.double_quoted()?,
            _ => self.unquoted(),
        };

        self.end_of_line()?;
        Ok(Some((key, value)))
    }

    fn ident(&mut self) -> &'a str {
        let start = self.pos;
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        {
            self.pos += 1;
        }
        &self.src[start..self.pos]
    }

    fn key(&mut self) -> Result<String, ParseError> {
        let mut key = self.ident();
        if key == "export" && matches!(self.peek(), Some(b' ' | b'\t')) {
            let after_export = self.pos;
            self.skip_blank();
            if self.peek() == Some(b'=') {
                // `export = x` assigns to a key named `export`
                self.pos = after_export;
            } else {
                key = self.ident();
            }
        }
        match key.as_bytes().first() {
            Some(b) if !b.is_ascii_digit() => Ok(key.to_owned()),
            _ => Err(self.err(ErrorKind::InvalidKey)),
        }
    }

    fn unquoted(&mut self) -> String {
        let start = self.pos;
        while let Some(b) = self.peek() {
            let after_blank = matches!(self.src.as_bytes()[self.pos - 1], b' ' | b'\t');
            if b == b'\n' || (b == b'#' && after_blank) {
                break;
            }
            self.pos += 1;
        }
        self.src[start..self.pos].trim_end().to_owned()
    }

    fn single_quoted(&mut self) -> Result<String, ParseError> {
        let opened = self.err(ErrorKind::UnterminatedQuote);
        self.bump();
        let start = self.pos;
        loop {
            match self.bump() {
                None => return Err(opened),
                Some(b'\'') => return Ok(self.src[start..self.pos - 1].to_owned()),
                Some(_) => {}
            }
        }
    }

    fn double_quoted(&mut self) -> Result<String, ParseError> {
        let opened = self.err(ErrorKind::UnterminatedQuote);
        self.bump();
        let mut out = String::new();
        let mut start = self.pos;
        loop {
            match self.bump() {
                None => return Err(opened),
                Some(b'"') => {
                    out.push_str(&self.src[start..self.pos - 1]);
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(&self.src[start..self.pos - 1]);
                    out.push(match self.bump() {
                        Some(b'n') => '\n',
                        Some(b'r') => '\r',
                        Some(b't') => '\t',
                        Some(b'"') => '"',
                        Some(b'\'') => '\'',
                        Some(b'\\') => '\\',
                        Some(b'$') => '$',
                        None => return Err(opened),
                        Some(_) => {
                            let c = self.src[self.pos - 1..].chars().next().unwrap_or('?');
                            return Err(self.err(ErrorKind::InvalidEscape(c)));
                        }
                    });
                    start = self.pos;
                }
                Some(_) => {}
            }
        }
    }

    fn end_of_line(&mut self) -> Result<(), ParseError> {
        self.skip_blank();
        if self.peek() == Some(b'#') {
            self.skip_to_newline();
        }
        match self.peek() {
            None => Ok(()),
            Some(b'\n') => {
                self.bump();
                Ok(())
            }
            Some(_) => Err(self.err(ErrorKind::TrailingCharacters)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> Vec<(String, String)> {
        parse(src).unwrap()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn err(src: &str) -> (usize, ErrorKind) {
        let e = parse(src).unwrap_err();
        (e.line, e.kind)
    }

    #[test]
    fn basics() {
        let src = "\u{feff}# comment\n\nA=1\nexport B = two words  \r\nC=\nexport=x\nD.E_f=é\n";
        assert_eq!(
            ok(src),
            pairs(&[
                ("A", "1"),
                ("B", "two words"),
                ("C", ""),
                ("export", "x"),
                ("D.E_f", "é")
            ])
        );
    }

    #[test]
    fn a_key_named_export() {
        assert_eq!(
            ok("export = a\nexport\t=b\nexport export = c\nexport  E=d\n"),
            pairs(&[
                ("export", "a"),
                ("export", "b"),
                ("export", "c"),
                ("E", "d")
            ])
        );
        assert_eq!(err("export \n"), (1, ErrorKind::InvalidKey));
    }

    #[test]
    fn comments() {
        assert_eq!(
            ok("A=x # c\nB=x#not\nC= # c\nD='y' # c\n  # indented\n"),
            pairs(&[("A", "x"), ("B", "x#not"), ("C", ""), ("D", "y")])
        );
    }

    #[test]
    fn quotes() {
        assert_eq!(
            ok("A='lit \\n $X # \"'\nB=\"a\\n\\t\\\"\\\\\\$é\"\nC=\"multi\nline\"\nD=''\n"),
            pairs(&[
                ("A", "lit \\n $X # \""),
                ("B", "a\n\t\"\\$é"),
                ("C", "multi\nline"),
                ("D", "")
            ])
        );
    }

    #[test]
    fn errors_report_the_line() {
        assert_eq!(err("A=1\nB\n"), (2, ErrorKind::MissingEquals));
        assert_eq!(err("A=1\n=2\n"), (2, ErrorKind::InvalidKey));
        assert_eq!(err("1A=2"), (1, ErrorKind::InvalidKey));
        assert_eq!(err("A-B=2"), (1, ErrorKind::MissingEquals));
        assert_eq!(err("A=\"x\ny\nB=1"), (1, ErrorKind::UnterminatedQuote));
        assert_eq!(err("A='x"), (1, ErrorKind::UnterminatedQuote));
        assert_eq!(err("A=\"a\nb\" junk\n"), (2, ErrorKind::TrailingCharacters));
        assert_eq!(err("A=\"\\é\""), (1, ErrorKind::InvalidEscape('é')));
        assert_eq!(
            parse("A=1\nB").unwrap_err().to_string(),
            "line 2: expected `=` after key"
        );
    }
}
