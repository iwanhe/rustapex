//! Reads the calls of an APEX SQL export without running anything.
//!
//! An export is a SQL*Plus script of anonymous PL/SQL blocks; each component is one call such as
//! `wwv_flow_imp_page.create_page_plug(p_id=>wwv_flow_imp.id(123), p_plug_name=>'Orders', …)`.
//! The lexer knows comments, string literals (`'…'` with `''`, and `q'[…]'`), numbers, names and
//! punctuation; the parser keeps every `wwv_flow_*.create_*` / `import_begin` call with its named
//! arguments as small expressions. Everything else (SQL*Plus commands, `begin … end;`) is skipped.
//! Input is untrusted: nesting is bounded and nothing is evaluated beyond literals.

use std::collections::BTreeMap;

/// Expressions nested deeper than this are kept as opaque text.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Str(String),
    Num(String),
    Name(String),
    Punct(&'static str),
}

#[derive(Debug, Clone)]
struct Located {
    token: Token,
    line: u32,
}

fn lex(text: &str) -> Vec<Located> {
    let bytes: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1u32;
    let n = bytes.len();
    while i < n {
        let c = bytes[i];
        if c == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '-' && i + 1 < n && bytes[i + 1] == '-' {
            while i < n && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < n && bytes[i + 1] == '*' {
            i += 2;
            while i < n && !(bytes[i] == '*' && i + 1 < n && bytes[i + 1] == '/') {
                if bytes[i] == '\n' {
                    line += 1;
                }
                i += 1;
            }
            i = (i + 2).min(n);
            continue;
        }
        let start_line = line;
        // q'[…]' and Q'<…>' quoting.
        if (c == 'q' || c == 'Q') && i + 2 < n && bytes[i + 1] == '\'' {
            let open = bytes[i + 2];
            let close = match open {
                '[' => ']',
                '(' => ')',
                '{' => '}',
                '<' => '>',
                other => other,
            };
            let mut j = i + 3;
            let mut s = String::new();
            while j < n && !(bytes[j] == close && j + 1 < n && bytes[j + 1] == '\'') {
                if bytes[j] == '\n' {
                    line += 1;
                }
                s.push(bytes[j]);
                j += 1;
            }
            out.push(Located {
                token: Token::Str(s),
                line: start_line,
            });
            i = (j + 2).min(n);
            continue;
        }
        if c == '\'' {
            let mut j = i + 1;
            let mut s = String::new();
            while j < n {
                if bytes[j] == '\'' {
                    if j + 1 < n && bytes[j + 1] == '\'' {
                        s.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                if bytes[j] == '\n' {
                    line += 1;
                }
                s.push(bytes[j]);
                j += 1;
            }
            out.push(Located {
                token: Token::Str(s),
                line: start_line,
            });
            i = (j + 1).min(n);
            continue;
        }
        if c.is_ascii_digit() {
            let mut j = i;
            while j < n && (bytes[j].is_ascii_digit() || bytes[j] == '.') {
                j += 1;
            }
            out.push(Located {
                token: Token::Num(bytes[i..j].iter().collect()),
                line,
            });
            i = j;
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '"' {
            let mut j = i;
            let mut s = String::new();
            loop {
                if j < n && bytes[j] == '"' {
                    j += 1;
                    while j < n && bytes[j] != '"' {
                        s.push(bytes[j]);
                        j += 1;
                    }
                    j = (j + 1).min(n);
                } else {
                    while j < n
                        && (bytes[j].is_alphanumeric() || matches!(bytes[j], '_' | '$' | '#'))
                    {
                        s.push(bytes[j]);
                        j += 1;
                    }
                }
                if j + 1 < n
                    && bytes[j] == '.'
                    && (bytes[j + 1].is_alphabetic() || bytes[j + 1] == '_' || bytes[j + 1] == '"')
                {
                    s.push('.');
                    j += 1;
                    continue;
                }
                break;
            }
            out.push(Located {
                token: Token::Name(s.to_ascii_lowercase()),
                line,
            });
            i = j;
            continue;
        }
        let two: String = bytes[i..(i + 2).min(n)].iter().collect();
        let punct = match two.as_str() {
            "=>" => Some("=>"),
            "||" => Some("||"),
            _ => None,
        };
        if let Some(p) = punct {
            out.push(Located {
                token: Token::Punct(p),
                line,
            });
            i += 2;
            continue;
        }
        let p = match c {
            '(' => Some("("),
            ')' => Some(")"),
            ',' => Some(","),
            ';' => Some(";"),
            '-' => Some("-"),
            _ => None,
        };
        if let Some(p) = p {
            out.push(Located {
                token: Token::Punct(p),
                line,
            });
        }
        i += 1;
    }
    out
}

/// A small expression of an argument.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Str(String),
    Num(String),
    Null,
    Name(String),
    Call(String, Vec<Expr>),
    Concat(Vec<Expr>),
    /// Too deep or not understood.
    Opaque,
}

impl Expr {
    /// The text the expression stands for, when it is built from literals only: string
    /// literals, `||`, `chr(10)`, `unistr('…')`, `wwv_flow_string.join(wwv_flow_t_varchar2(…))`,
    /// the last argument of `nvl(…)`, and the number inside `wwv_flow_imp.id(n)`.
    pub fn text(&self) -> Option<String> {
        match self {
            Expr::Str(s) => Some(s.clone()),
            Expr::Num(n) => Some(n.clone()),
            Expr::Concat(parts) => parts
                .iter()
                .map(Expr::text)
                .collect::<Option<Vec<_>>>()
                .map(|v| v.concat()),
            Expr::Call(name, args) => {
                let last = name.rsplit('.').next().unwrap_or(name);
                match last {
                    "id" if name.starts_with("wwv_flow") => args.first().and_then(Expr::text),
                    "nvl" => args.last().and_then(Expr::text),
                    "chr" => args
                        .first()
                        .and_then(Expr::text)
                        .and_then(|n| n.parse::<u32>().ok())
                        .and_then(char::from_u32)
                        .map(String::from),
                    "unistr" => args.first().and_then(Expr::text).map(|s| unistr(&s)),
                    "join" | "wwv_flow_t_varchar2" => {
                        let parts: Vec<String> = args.iter().filter_map(Expr::text).collect();
                        Some(if last == "join" {
                            parts.concat()
                        } else {
                            parts.join("\n")
                        })
                    }
                    _ => None,
                }
            }
            Expr::Null | Expr::Name(_) | Expr::Opaque => None,
        }
    }
}

fn unistr(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && i + 4 < chars.len() {
            let hex: String = chars[i + 1..i + 5].iter().collect();
            if let Some(c) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                out.push(c);
                i += 5;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// One `create_*` call of the export.
#[derive(Debug, Clone)]
pub struct Call {
    /// The procedure, lower case, without its package (`create_page_plug`).
    pub procedure: String,
    /// Named arguments without their `p_` prefix (`plug_name`).
    pub args: BTreeMap<String, Expr>,
    /// Where the call starts.
    pub file: String,
    pub line: u32,
}

impl Call {
    pub fn text(&self, name: &str) -> Option<String> {
        self.args.get(name).and_then(Expr::text)
    }

    /// A Y/N flag, upper-cased.
    pub fn flag(&self, name: &str) -> Option<String> {
        self.text(name).map(|v| v.trim().to_ascii_uppercase())
    }

    /// A PL/SQL boolean (`true`) or a Y flag.
    pub fn boolean(&self, name: &str) -> bool {
        match self.args.get(name) {
            Some(Expr::Name(n)) => n == "true",
            Some(e) => e
                .text()
                .is_some_and(|t| t.eq_ignore_ascii_case("Y") || t.eq_ignore_ascii_case("true")),
            None => false,
        }
    }

    pub fn number(&self, name: &str) -> Option<u64> {
        self.text(name).and_then(|v| v.trim().parse().ok())
    }
}

struct Parser<'a> {
    tokens: &'a [Located],
    at: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|t| &t.token)
    }

    fn punct(&self, p: &str) -> bool {
        matches!(self.peek(), Some(Token::Punct(q)) if *q == p)
    }

    fn expr(&mut self, depth: usize) -> Expr {
        let mut parts = vec![self.term(depth)];
        while self.punct("||") {
            self.at += 1;
            parts.push(self.term(depth));
        }
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Expr::Concat(parts)
        }
    }

    fn term(&mut self, depth: usize) -> Expr {
        let Some(token) = self.peek().cloned() else {
            return Expr::Opaque;
        };
        match token {
            Token::Str(s) => {
                self.at += 1;
                Expr::Str(s)
            }
            Token::Num(n) => {
                self.at += 1;
                Expr::Num(n)
            }
            Token::Punct("-") => {
                self.at += 1;
                match self.term(depth) {
                    Expr::Num(n) => Expr::Num(format!("-{n}")),
                    _ => Expr::Opaque,
                }
            }
            Token::Name(name) => {
                self.at += 1;
                if name == "null" {
                    return Expr::Null;
                }
                if !self.punct("(") {
                    return Expr::Name(name);
                }
                self.at += 1;
                if depth >= MAX_DEPTH {
                    self.skip_group();
                    return Expr::Opaque;
                }
                let mut args = Vec::new();
                while let Some(t) = self.peek() {
                    if matches!(t, Token::Punct(")")) {
                        self.at += 1;
                        break;
                    }
                    if matches!(t, Token::Punct(",")) {
                        self.at += 1;
                        continue;
                    }
                    // Named arguments inside nested calls keep only their value.
                    if matches!(t, Token::Name(_))
                        && matches!(
                            self.tokens.get(self.at + 1).map(|t| &t.token),
                            Some(Token::Punct("=>"))
                        )
                    {
                        self.at += 2;
                    }
                    let before = self.at;
                    args.push(self.expr(depth + 1));
                    if self.at == before {
                        self.at += 1;
                    }
                }
                Expr::Call(name, args)
            }
            Token::Punct(_) => Expr::Opaque,
        }
    }

    /// Skips to the parenthesis that closes the one just opened.
    fn skip_group(&mut self) {
        let mut open = 1usize;
        while let Some(t) = self.peek().cloned() {
            self.at += 1;
            match t {
                Token::Punct("(") => open += 1,
                Token::Punct(")") => {
                    open -= 1;
                    if open == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}

fn is_export_call(name: &str) -> Option<&str> {
    let (package, procedure) = name.rsplit_once('.')?;
    let package = package.rsplit('.').next().unwrap_or(package);
    let ours = package.starts_with("wwv_flow_imp") || package == "wwv_flow_api";
    (ours && (procedure.starts_with("create_") || procedure == "import_begin")).then_some(procedure)
}

/// The export calls of one file, in order.
pub fn calls(file: &str, text: &str) -> Vec<Call> {
    let tokens = lex(text);
    let mut parser = Parser {
        tokens: &tokens,
        at: 0,
    };
    let mut out = Vec::new();
    while parser.at < tokens.len() {
        let located = &tokens[parser.at];
        let name = match &located.token {
            Token::Name(name) => name.clone(),
            _ => {
                parser.at += 1;
                continue;
            }
        };
        let procedure = is_export_call(&name).map(str::to_owned);
        let opens = matches!(
            tokens.get(parser.at + 1).map(|t| &t.token),
            Some(Token::Punct("("))
        );
        let (Some(procedure), true) = (procedure, opens) else {
            parser.at += 1;
            continue;
        };
        let line = located.line;
        parser.at += 2;
        let mut args = BTreeMap::new();
        while let Some(t) = parser.peek().cloned() {
            match t {
                Token::Punct(")") => {
                    parser.at += 1;
                    break;
                }
                Token::Punct(",") => parser.at += 1,
                Token::Name(arg)
                    if matches!(
                        tokens.get(parser.at + 1).map(|t| &t.token),
                        Some(Token::Punct("=>"))
                    ) =>
                {
                    parser.at += 2;
                    let value = parser.expr(1);
                    args.insert(arg.strip_prefix("p_").unwrap_or(&arg).to_owned(), value);
                }
                _ => {
                    let before = parser.at;
                    parser.expr(1);
                    if parser.at == before {
                        parser.at += 1;
                    }
                }
            }
        }
        out.push(Call {
            procedure,
            args,
            file: file.to_owned(),
            line,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn literals_quotes_and_joins() {
        let text = r#"
prompt --application/pages/page_00010
begin
-- a comment with wwv_flow_imp_page.create_page(
wwv_flow_imp_page.create_page_plug(
 p_id=>wwv_flow_imp.id(1234)
,p_plug_name=>'It''s mine'
,p_plug_source=>wwv_flow_string.join(wwv_flow_t_varchar2(
'select id,',
'  name from orders'))
,p_q=>q'[a 'quoted' value]'
,p_u=>unistr('caf\00e9')
,p_c=>'a'||chr(10)||'b'
,p_name=>nvl(wwv_flow_application_install.get_application_name,'Sample')
,p_neg=>-1
,p_x=>null
);
end;
/
"#;
        let calls = calls("f100.sql", text);
        assert_eq!(calls.len(), 1);
        let c = &calls[0];
        assert_eq!(c.procedure, "create_page_plug");
        assert_eq!(c.line, 5);
        assert_eq!(c.text("id").unwrap(), "1234");
        assert_eq!(c.text("plug_name").unwrap(), "It's mine");
        assert_eq!(
            c.text("plug_source").unwrap(),
            "select id,\n  name from orders"
        );
        assert_eq!(c.text("q").unwrap(), "a 'quoted' value");
        assert_eq!(c.text("u").unwrap(), "café");
        assert_eq!(c.text("c").unwrap(), "a\nb");
        assert_eq!(c.text("name").unwrap(), "Sample");
        assert_eq!(c.text("neg").unwrap(), "-1");
        assert_eq!(c.text("x"), None);
    }

    #[test]
    fn only_export_calls_are_kept_and_garbage_does_not_loop() {
        let text = "begin dbms_output.put_line('x'); wwv_flow_api.create_page(p_id=>1, p_name=>'Home'); end;\n\
                    wwv_flow_imp.import_begin(p_release=>'23.2.0');\n\
                    wwv_flow_imp_page.create_page_item(p_name=>'P1_X',,,=>)) ;(( '' unterminated";
        let calls = calls("x.sql", text);
        let names: Vec<_> = calls.iter().map(|c| c.procedure.as_str()).collect();
        assert_eq!(names, ["create_page", "import_begin", "create_page_item"]);
        assert_eq!(calls[2].text("name").unwrap(), "P1_X");
    }

    #[test]
    fn deep_nesting_is_bounded() {
        let deep = format!(
            "wwv_flow_imp_page.create_page(p_x=>{}1{})",
            "f(".repeat(10_000),
            ")".repeat(10_000)
        );
        let calls = calls("x.sql", &deep);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].text("x"), None);
    }
}
