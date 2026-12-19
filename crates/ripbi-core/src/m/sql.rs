//! Identifier walk for native SQL evidence only. No SQL or connection text
//! reaches the result. Unsupported statement shapes are opaque.
use std::collections::BTreeSet;

#[derive(Debug)]
enum Token {
    Word(String),
    Quoted(String, bool),
    Dot,
    Open,
    Other,
}

fn lex(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let token = match c {
            c if c.is_whitespace() => continue,
            '-' if chars.next_if_eq(&'-').is_some() => {
                for c in chars.by_ref() {
                    if c == '\n' || c == '\r' {
                        break;
                    }
                }
                continue;
            }
            '/' if chars.next_if_eq(&'*').is_some() => {
                let mut depth = 1;
                while let Some(c) = chars.next() {
                    if c == '/' && chars.next_if_eq(&'*').is_some() {
                        depth += 1;
                    } else if c == '*' && chars.next_if_eq(&'/').is_some() {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                }
                continue;
            }
            '.' => Token::Dot,
            '(' => Token::Open,
            '\'' | '"' | '[' | '`' => {
                let close = if c == '[' { ']' } else { c };
                let mut name = String::new();
                loop {
                    let Some(ch) = chars.next() else {
                        return Vec::new();
                    };
                    if ch == close && chars.next_if_eq(&close).is_none() {
                        break;
                    }
                    if c != '\'' {
                        name.push(ch);
                    }
                }
                if c == '\'' {
                    Token::Other
                } else {
                    Token::Quoted(name, c == '`')
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut word = c.to_string();
                while let Some(c) = chars.next_if(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
                {
                    word.push(c);
                }
                Token::Word(word)
            }
            _ => Token::Other,
        };
        tokens.push(token);
    }
    tokens
}

fn relation(tokens: &[Token]) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut tokens = tokens;
    loop {
        match tokens.first()? {
            Token::Word(s)
                if ![
                    "select", "from", "join", "where", "values", "lateral", "only", "unnest",
                    "table",
                ]
                .iter()
                .any(|k| s.eq_ignore_ascii_case(k)) =>
            {
                parts.push(s.clone())
            }
            Token::Quoted(s, _) if !s.is_empty() => parts.push(s.clone()),
            _ => return None,
        }
        if parts.len() > 3 {
            return None;
        }
        tokens = &tokens[1..];
        match tokens.first() {
            Some(Token::Dot) => tokens = &tokens[1..],
            Some(Token::Open) => return None,
            _ => break,
        }
    }
    Some(parts)
}

pub(super) fn relations(sql: &str) -> BTreeSet<Vec<String>> {
    let tokens = lex(sql);
    let mut identifiers = BTreeSet::new();
    // A name after FROM may be a CTE alias. Avoid reporting it as a physical object.
    if tokens
        .iter()
        .any(|t| matches!(t,Token::Word(s) if s.eq_ignore_ascii_case("with")))
    {
        return identifiers;
    }
    for (i, token) in tokens.iter().enumerate() {
        if matches!(token, Token::Word(w) if w.eq_ignore_ascii_case("from") || w.eq_ignore_ascii_case("join"))
            && let Some(mut parts) = relation(&tokens[i + 1..])
        {
            // BigQuery permits a single backtick pair around the entire path.
            if parts.len() == 1
                && matches!(tokens.get(i + 1), Some(Token::Quoted(_, true)))
                && parts[0].matches('.').count() == 2
            {
                parts = parts[0].split('.').map(str::to_owned).collect();
            }
            if parts.iter().all(|s| !s.is_empty()) {
                identifiers.insert(parts);
            }
        }
    }
    identifiers
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_relation_positions_with_static_names_count() {
        let names = relations(
            "SELECT 'FROM nope' FROM [dbo].[Sa]]les] a /* JOIN fake */\n\
            JOIN \"dim\".\"Product\" p ON 1=1 -- from fake\nJOIN `my-project.dataset.orders` o ON 1=1",
        );
        assert_eq!(names.len(), 3);
        assert!(names.contains(&vec!["dbo".to_string(), "Sa]les".to_string()]));
        assert!(names.contains(&vec![
            "my-project".into(),
            "dataset".into(),
            "orders".into()
        ]));
        for sql in [
            "with x as (select 1) select * from x",
            "select * from fn()",
            "select * from @dynamic",
            "select * from (select 1) alias",
            "select * from [unfinished",
            "from db..table",
        ] {
            assert!(relations(sql).is_empty(), "{sql}");
        }
    }
}
