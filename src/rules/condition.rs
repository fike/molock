// SPDX-FileCopyrightText: 2026 Molock Team
// SPDX-License-Identifier: Apache-2.0

use crate::rules::ExecutionContext;
use anyhow::Context;
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;

/// A pre-compiled boolean condition expression evaluated against an HTTP request context.
#[derive(Debug, Clone)]
pub struct CompiledCondition {
    root: Expr,
    uses_body: bool,
}

impl CompiledCondition {
    /// Parses and compiles a condition expression, validating syntax and any inline `matches` regexes.
    ///
    /// # Errors
    ///
    /// Returns an error if the expression is empty, contains invalid syntax, has trailing tokens,
    /// or contains an invalid regular expression for a `matches` comparison.
    pub fn compile(source: &str) -> anyhow::Result<Self> {
        let tokens = tokenize(source)?;
        if tokens.is_empty() {
            anyhow::bail!("Condition expression cannot be empty");
        }
        let mut parser = Parser { tokens, pos: 0 };
        let root = parser.parse_or()?;
        if let Some(tok) = parser.peek() {
            anyhow::bail!("Unexpected trailing token '{tok:?}' in condition '{source}'");
        }
        let uses_body = expr_uses_body(&root);
        Ok(Self { root, uses_body })
    }

    /// Returns `true` if evaluating this condition reads from the parsed JSON request `body`.
    #[must_use]
    pub const fn uses_body(&self) -> bool {
        self.uses_body
    }

    /// Evaluates the compiled condition against the incoming request context.
    #[must_use]
    pub fn evaluate(
        &self,
        ctx: &ExecutionContext,
        request_count: u64,
        parsed_body: Option<&Value>,
    ) -> bool {
        eval_bool(&self.root, ctx, request_count, parsed_body)
    }
}

#[derive(Debug, Clone)]
enum Expr {
    Or(Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Cmp {
        lhs: Box<Expr>,
        op: CmpOp,
        rhs: Box<Expr>,
        compiled_regex: Option<Regex>,
    },
    List(Vec<Expr>),
    Lit(LitValue),
    Path(PathExpr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    EndsWith,
    Matches,
    In,
}

#[derive(Debug, Clone)]
enum LitValue {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
}

#[derive(Debug, Clone)]
struct PathExpr {
    root: String,
    segments: Vec<PathSegment>,
}

#[derive(Debug, Clone)]
enum PathSegment {
    Field(String),
    Index(usize),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Dot,
    Or,
    And,
    Not,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    StartsWith,
    EndsWith,
    Matches,
    In,
    True,
    False,
    Null,
    Minus,
    Int(i128),
    Float(f64),
    Str(String),
    Ident(String),
}

fn expr_uses_body(expr: &Expr) -> bool {
    match expr {
        Expr::Or(l, r) | Expr::And(l, r) | Expr::Cmp { lhs: l, rhs: r, .. } => {
            expr_uses_body(l) || expr_uses_body(r)
        }
        Expr::Not(inner) => expr_uses_body(inner),
        Expr::List(items) => items.iter().any(expr_uses_body),
        Expr::Lit(_) => false,
        Expr::Path(path) => path.root == "body",
    }
}

fn tokenize(input: &str) -> anyhow::Result<Vec<Token>> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }

        match ch {
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '[' => {
                tokens.push(Token::LBracket);
                i += 1;
            }
            ']' => {
                tokens.push(Token::RBracket);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            '.' => {
                tokens.push(Token::Dot);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '=' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    i += 2;
                } else {
                    i += 1;
                }
                tokens.push(Token::Eq);
            }
            '!' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ne);
                    i += 2;
                } else {
                    tokens.push(Token::Not);
                    i += 1;
                }
            }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Le);
                    i += 2;
                } else {
                    tokens.push(Token::Lt);
                    i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    tokens.push(Token::Ge);
                    i += 2;
                } else {
                    tokens.push(Token::Gt);
                    i += 1;
                }
            }
            '&' => {
                if i + 1 < chars.len() && chars[i + 1] == '&' {
                    tokens.push(Token::And);
                    i += 2;
                } else {
                    anyhow::bail!("Unexpected '&' at position {i} in condition '{input}'");
                }
            }
            '|' => {
                if i + 1 < chars.len() && chars[i + 1] == '|' {
                    tokens.push(Token::Or);
                    i += 2;
                } else {
                    anyhow::bail!("Unexpected '|' at position {i} in condition '{input}'");
                }
            }
            '\'' | '"' => {
                let quote = ch;
                i += 1;
                let mut value = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    if c == '\\' {
                        i += 1;
                        if i >= chars.len() {
                            anyhow::bail!("Unterminated escape in string literal");
                        }
                        match chars[i] {
                            'n' => value.push('\n'),
                            'r' => value.push('\r'),
                            't' => value.push('\t'),
                            other => value.push(other),
                        }
                        i += 1;
                    } else if c == quote {
                        closed = true;
                        i += 1;
                        break;
                    } else {
                        value.push(c);
                        i += 1;
                    }
                }
                if !closed {
                    anyhow::bail!("Unterminated string literal in condition '{input}'");
                }
                tokens.push(Token::Str(value));
            }
            c if c.is_ascii_digit() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i + 1 < chars.len() && chars[i] == '.' && chars[i + 1].is_ascii_digit() {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                    let slice: String = chars[start..i].iter().collect();
                    let val: f64 = slice
                        .parse()
                        .with_context(|| format!("Invalid float literal '{slice}'"))?;
                    tokens.push(Token::Float(val));
                } else {
                    let slice: String = chars[start..i].iter().collect();
                    let val: i128 = slice
                        .parse()
                        .with_context(|| format!("Invalid integer literal '{slice}'"))?;
                    tokens.push(Token::Int(val));
                }
            }
            c if is_ident_start(c) => {
                let start = i;
                while i < chars.len() && is_ident_continue(chars[i]) {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                let tok = match word.to_ascii_lowercase().as_str() {
                    "or" => Token::Or,
                    "and" => Token::And,
                    "not" => Token::Not,
                    "contains" => Token::Contains,
                    "starts_with" => Token::StartsWith,
                    "ends_with" => Token::EndsWith,
                    "matches" => Token::Matches,
                    "in" => Token::In,
                    "true" => Token::True,
                    "false" => Token::False,
                    "null" | "none" | "nil" => Token::Null,
                    _ => Token::Ident(word),
                };
                tokens.push(tok);
            }
            other => {
                anyhow::bail!("Unexpected character '{other}' at position {i} in '{input}'");
            }
        }
    }

    Ok(tokens)
}

const fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

const fn is_ident_continue(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let tok = self.tokens.get(self.pos).cloned();
        if tok.is_some() {
            self.pos += 1;
        }
        tok
    }

    fn expect(&mut self, expected: &Token) -> anyhow::Result<()> {
        match self.next() {
            Some(ref tok) if tok == expected => Ok(()),
            Some(other) => anyhow::bail!("Expected {expected:?}, got {other:?}"),
            None => anyhow::bail!("Expected {expected:?}, reached end of condition"),
        }
    }

    fn parse_or(&mut self) -> anyhow::Result<Expr> {
        let mut expr = self.parse_and()?;
        while matches!(self.peek(), Some(Token::Or)) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            expr = Expr::Or(Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    fn parse_and(&mut self) -> anyhow::Result<Expr> {
        let mut expr = self.parse_not()?;
        while matches!(self.peek(), Some(Token::And)) {
            self.pos += 1;
            let rhs = self.parse_not()?;
            expr = Expr::And(Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    fn parse_not(&mut self) -> anyhow::Result<Expr> {
        if matches!(self.peek(), Some(Token::Not)) {
            self.pos += 1;
            let inner = self.parse_not()?;
            return Ok(Expr::Not(Box::new(inner)));
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> anyhow::Result<Expr> {
        let lhs = self.parse_primary()?;
        let Some(op) = self.peek().and_then(token_to_cmp_op) else {
            return Ok(lhs);
        };
        self.pos += 1;
        let rhs = self.parse_primary()?;

        let compiled_regex = if op == CmpOp::Matches {
            if let Expr::Lit(LitValue::Str(ref pattern)) = rhs {
                let re = Regex::new(pattern)
                    .with_context(|| format!("Invalid regex pattern '{pattern}' in condition"))?;
                Some(re)
            } else {
                None
            }
        } else {
            None
        };

        Ok(Expr::Cmp {
            lhs: Box::new(lhs),
            op,
            rhs: Box::new(rhs),
            compiled_regex,
        })
    }

    fn parse_primary(&mut self) -> anyhow::Result<Expr> {
        let tok = self
            .next()
            .ok_or_else(|| anyhow::anyhow!("Unexpected end of condition expression"))?;

        match tok {
            Token::LParen => {
                let inner = self.parse_or()?;
                self.expect(&Token::RParen)?;
                Ok(inner)
            }
            Token::LBracket => {
                let mut items = Vec::new();
                if !matches!(self.peek(), Some(Token::RBracket)) {
                    loop {
                        items.push(self.parse_or()?);
                        if matches!(self.peek(), Some(Token::Comma)) {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                }
                self.expect(&Token::RBracket)?;
                Ok(Expr::List(items))
            }
            Token::Minus => match self.next() {
                Some(Token::Int(n)) => Ok(Expr::Lit(LitValue::Int(-n))),
                Some(Token::Float(f)) => Ok(Expr::Lit(LitValue::Float(-f))),
                other => anyhow::bail!("Expected numeric literal after '-', got {other:?}"),
            },
            Token::Null => Ok(Expr::Lit(LitValue::Null)),
            Token::True => Ok(Expr::Lit(LitValue::Bool(true))),
            Token::False => Ok(Expr::Lit(LitValue::Bool(false))),
            Token::Int(n) => Ok(Expr::Lit(LitValue::Int(n))),
            Token::Float(f) => Ok(Expr::Lit(LitValue::Float(f))),
            Token::Str(s) => Ok(Expr::Lit(LitValue::Str(s))),
            Token::Ident(root) => {
                let mut segments = Vec::new();
                loop {
                    if matches!(self.peek(), Some(Token::Dot)) {
                        self.pos += 1;
                        let field = match self.next() {
                            Some(Token::Ident(name)) => name,
                            other => anyhow::bail!("Expected field name after '.', got {other:?}"),
                        };
                        segments.push(PathSegment::Field(field));
                    } else if matches!(self.peek(), Some(Token::LBracket)) {
                        self.pos += 1;
                        match self.next() {
                            Some(Token::Int(idx)) => {
                                let idx_usize = usize::try_from(idx).map_err(|_| {
                                    anyhow::anyhow!("Negative or out-of-range array index {idx}")
                                })?;
                                segments.push(PathSegment::Index(idx_usize));
                            }
                            Some(Token::Str(key)) => {
                                segments.push(PathSegment::Field(key));
                            }
                            other => {
                                anyhow::bail!(
                                    "Expected index or string key inside '[...]', got {other:?}"
                                )
                            }
                        }
                        self.expect(&Token::RBracket)?;
                    } else {
                        break;
                    }
                }
                Ok(Expr::Path(PathExpr { root, segments }))
            }
            other => anyhow::bail!("Unexpected token '{other:?}' in condition expression"),
        }
    }
}

const fn token_to_cmp_op(tok: &Token) -> Option<CmpOp> {
    match tok {
        Token::Eq => Some(CmpOp::Eq),
        Token::Ne => Some(CmpOp::Ne),
        Token::Lt => Some(CmpOp::Lt),
        Token::Le => Some(CmpOp::Le),
        Token::Gt => Some(CmpOp::Gt),
        Token::Ge => Some(CmpOp::Ge),
        Token::Contains => Some(CmpOp::Contains),
        Token::StartsWith => Some(CmpOp::StartsWith),
        Token::EndsWith => Some(CmpOp::EndsWith),
        Token::Matches => Some(CmpOp::Matches),
        Token::In => Some(CmpOp::In),
        _ => None,
    }
}

enum EvalVal<'a> {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(Cow<'a, str>),
    Json(&'a Value),
    List(Vec<EvalVal<'a>>),
}

fn eval_bool(
    expr: &Expr,
    ctx: &ExecutionContext,
    request_count: u64,
    parsed_body: Option<&Value>,
) -> bool {
    match expr {
        Expr::Or(l, r) => {
            eval_bool(l, ctx, request_count, parsed_body)
                || eval_bool(r, ctx, request_count, parsed_body)
        }
        Expr::And(l, r) => {
            eval_bool(l, ctx, request_count, parsed_body)
                && eval_bool(r, ctx, request_count, parsed_body)
        }
        Expr::Not(inner) => !eval_bool(inner, ctx, request_count, parsed_body),
        other => val_truthy(&eval_val(other, ctx, request_count, parsed_body)),
    }
}

fn eval_val<'a>(
    expr: &'a Expr,
    ctx: &'a ExecutionContext,
    request_count: u64,
    parsed_body: Option<&'a Value>,
) -> EvalVal<'a> {
    match expr {
        Expr::Or(..) | Expr::And(..) | Expr::Not(..) => {
            EvalVal::Bool(eval_bool(expr, ctx, request_count, parsed_body))
        }
        Expr::Cmp {
            lhs,
            op,
            rhs,
            compiled_regex,
        } => {
            let lval = eval_val(lhs, ctx, request_count, parsed_body);
            let rval = eval_val(rhs, ctx, request_count, parsed_body);
            EvalVal::Bool(compare_vals(&lval, *op, &rval, compiled_regex.as_ref()))
        }
        Expr::List(items) => EvalVal::List(
            items
                .iter()
                .map(|item| eval_val(item, ctx, request_count, parsed_body))
                .collect(),
        ),
        Expr::Lit(lit) => match lit {
            LitValue::Null => EvalVal::Null,
            LitValue::Bool(b) => EvalVal::Bool(*b),
            LitValue::Int(n) => EvalVal::Int(*n),
            LitValue::Float(f) => EvalVal::Float(*f),
            LitValue::Str(s) => EvalVal::Str(Cow::Borrowed(s)),
        },
        Expr::Path(path) => resolve_path(path, ctx, request_count, parsed_body),
    }
}

fn resolve_path<'a>(
    path: &PathExpr,
    ctx: &'a ExecutionContext,
    request_count: u64,
    parsed_body: Option<&'a Value>,
) -> EvalVal<'a> {
    let segs = path.segments.as_slice();
    match path.root.as_str() {
        "request_count" => {
            if segs.is_empty() {
                EvalVal::Int(i128::from(request_count))
            } else {
                EvalVal::Null
            }
        }
        "method" => apply_string_tail(Some(Cow::Borrowed(&ctx.method)), segs),
        "path" => apply_string_tail(Some(Cow::Borrowed(&ctx.path)), segs),
        "client_ip" => apply_string_tail(Some(Cow::Borrowed(&ctx.client_ip)), segs),
        "headers" => match segs {
            [PathSegment::Field(key), rest @ ..] if rest.is_empty() || is_length_only(rest) => {
                if key == "length" && rest.is_empty() {
                    let exact = ctx
                        .headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("length"))
                        .map(|(_, v)| Cow::Borrowed(v.as_str()));
                    if exact.is_some() {
                        return apply_string_tail(exact, &[]);
                    }
                    return EvalVal::Int(i128::try_from(ctx.headers.len()).unwrap_or(i128::MAX));
                }
                let val = ctx
                    .headers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(key))
                    .map(|(_, v)| Cow::Borrowed(v.as_str()));
                apply_string_tail(val, rest)
            }
            _ => EvalVal::Null,
        },
        "query" => match segs {
            [PathSegment::Field(key), rest @ ..] => {
                let val = url::form_urlencoded::parse(ctx.query.as_bytes())
                    .find(|(k, _)| k.as_ref() == key)
                    .map(|(_, v)| Cow::Owned(v.into_owned()));
                apply_string_tail(val, rest)
            }
            _ => EvalVal::Null,
        },
        "params" => match segs {
            [PathSegment::Field(key), rest @ ..] => {
                let val = ctx.path_params.get(key).map(|v| Cow::Borrowed(v.as_str()));
                apply_string_tail(val, rest)
            }
            _ => EvalVal::Null,
        },
        "body" => {
            let Some(mut cur) = parsed_body else {
                return EvalVal::Null;
            };
            for (idx, seg) in segs.iter().enumerate() {
                match seg {
                    PathSegment::Field(field) => {
                        if let Some(next) = cur.get(field) {
                            cur = next;
                        } else if field == "length" && idx + 1 == segs.len() {
                            return json_length(cur);
                        } else {
                            return EvalVal::Null;
                        }
                    }
                    PathSegment::Index(arr_idx) => {
                        if let Some(next) = cur.get(*arr_idx) {
                            cur = next;
                        } else {
                            return EvalVal::Null;
                        }
                    }
                }
            }
            if matches!(cur, Value::Null) {
                EvalVal::Null
            } else {
                EvalVal::Json(cur)
            }
        }
        other => {
            let val = ctx
                .path_params
                .get(other)
                .map(|v| Cow::Borrowed(v.as_str()));
            apply_string_tail(val, segs)
        }
    }
}

fn is_length_only(rest: &[PathSegment]) -> bool {
    matches!(rest, [PathSegment::Field(f)] if f == "length")
}

fn apply_string_tail<'a>(val: Option<Cow<'a, str>>, rest: &[PathSegment]) -> EvalVal<'a> {
    let Some(s) = val else {
        return EvalVal::Null;
    };
    if rest.is_empty() {
        EvalVal::Str(s)
    } else if is_length_only(rest) {
        EvalVal::Int(i128::try_from(s.chars().count()).unwrap_or(i128::MAX))
    } else {
        EvalVal::Null
    }
}

fn json_length(val: &Value) -> EvalVal<'_> {
    match val {
        Value::Array(arr) => EvalVal::Int(i128::try_from(arr.len()).unwrap_or(i128::MAX)),
        Value::Object(obj) => EvalVal::Int(i128::try_from(obj.len()).unwrap_or(i128::MAX)),
        Value::String(s) => EvalVal::Int(i128::try_from(s.chars().count()).unwrap_or(i128::MAX)),
        _ => EvalVal::Null,
    }
}

fn normalize_eval<'a>(val: &'a EvalVal<'a>) -> EvalVal<'a> {
    match val {
        EvalVal::Json(v) => match v {
            Value::Null => EvalVal::Null,
            Value::Bool(b) => EvalVal::Bool(*b),
            Value::Number(num) => {
                if let Some(i) = num.as_i64() {
                    EvalVal::Int(i128::from(i))
                } else if let Some(u) = num.as_u64() {
                    EvalVal::Int(i128::from(u))
                } else if let Some(f) = num.as_f64() {
                    EvalVal::Float(f)
                } else {
                    EvalVal::Null
                }
            }
            Value::String(s) => EvalVal::Str(Cow::Borrowed(s)),
            other => EvalVal::Json(other),
        },
        EvalVal::Null => EvalVal::Null,
        EvalVal::Bool(b) => EvalVal::Bool(*b),
        EvalVal::Int(i) => EvalVal::Int(*i),
        EvalVal::Float(f) => EvalVal::Float(*f),
        EvalVal::Str(s) => EvalVal::Str(Cow::Borrowed(s.as_ref())),
        EvalVal::List(_) => EvalVal::Null, // List handled specially by `in`
    }
}

fn val_truthy(val: &EvalVal<'_>) -> bool {
    match val {
        EvalVal::Null => false,
        EvalVal::Bool(b) => *b,
        EvalVal::Int(i) => *i != 0,
        EvalVal::Float(f) => *f != 0.0 && !f.is_nan(),
        EvalVal::Str(s) => !s.is_empty(),
        EvalVal::List(items) => !items.is_empty(),
        EvalVal::Json(v) => match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        },
    }
}

#[derive(Clone, Copy)]
enum Num {
    Int(i128),
    Float(f64),
}

fn as_num(val: &EvalVal<'_>, parse_str: bool) -> Option<Num> {
    match val {
        EvalVal::Int(i) => Some(Num::Int(*i)),
        EvalVal::Float(f) => Some(Num::Float(*f)),
        EvalVal::Str(s) if parse_str => {
            let trimmed = s.trim();
            if let Ok(i) = trimmed.parse::<i128>() {
                Some(Num::Int(i))
            } else if let Ok(f) = trimmed.parse::<f64>() {
                Some(Num::Float(f))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[allow(clippy::cast_precision_loss)]
fn cmp_nums(a: Num, b: Num) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Num::Int(x), Num::Int(y)) => Some(x.cmp(&y)),
        (Num::Int(x), Num::Float(y)) => (x as f64).partial_cmp(&y),
        (Num::Float(x), Num::Int(y)) => x.partial_cmp(&(y as f64)),
        (Num::Float(x), Num::Float(y)) => x.partial_cmp(&y),
    }
}

fn vals_equal(lhs: &EvalVal<'_>, rhs: &EvalVal<'_>) -> bool {
    let l = normalize_eval(lhs);
    let r = normalize_eval(rhs);

    match (&l, &r) {
        (EvalVal::Null, EvalVal::Null) => true,
        (EvalVal::Bool(a), EvalVal::Bool(b)) => a == b,
        (EvalVal::Str(a), EvalVal::Str(b)) => a == b,
        (EvalVal::Json(a), EvalVal::Json(b)) => a == b,
        _ => {
            let l_is_num = matches!(l, EvalVal::Int(_) | EvalVal::Float(_));
            let r_is_num = matches!(r, EvalVal::Int(_) | EvalVal::Float(_));
            if l_is_num || r_is_num {
                match (as_num(&l, true), as_num(&r, true)) {
                    (Some(na), Some(nb)) => cmp_nums(na, nb) == Some(std::cmp::Ordering::Equal),
                    _ => false,
                }
            } else {
                false
            }
        }
    }
}

fn compare_vals(
    lhs: &EvalVal<'_>,
    op: CmpOp,
    rhs: &EvalVal<'_>,
    compiled_regex: Option<&Regex>,
) -> bool {
    match op {
        CmpOp::Eq => vals_equal(lhs, rhs),
        CmpOp::Ne => !vals_equal(lhs, rhs),
        CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge => {
            let l = normalize_eval(lhs);
            let r = normalize_eval(rhs);
            let ord = match (as_num(&l, true), as_num(&r, true)) {
                (Some(na), Some(nb)) => cmp_nums(na, nb),
                _ => match (&l, &r) {
                    (EvalVal::Str(a), EvalVal::Str(b)) => Some(a.as_ref().cmp(b.as_ref())),
                    _ => None,
                },
            };
            ord.is_some_and(|o| match op {
                CmpOp::Lt => o == std::cmp::Ordering::Less,
                CmpOp::Le => o != std::cmp::Ordering::Greater,
                CmpOp::Gt => o == std::cmp::Ordering::Greater,
                CmpOp::Ge => o != std::cmp::Ordering::Less,
                _ => false,
            })
        }
        CmpOp::Contains => {
            let l = normalize_eval(lhs);
            let r = normalize_eval(rhs);
            match (&l, &r) {
                (EvalVal::Str(a), EvalVal::Str(b)) => a.contains(b.as_ref()),
                (EvalVal::Json(Value::Array(items)), _) => items.iter().any(|item| {
                    let ev = EvalVal::Json(item);
                    vals_equal(&ev, &r)
                }),
                _ => false,
            }
        }
        CmpOp::StartsWith => {
            let l = normalize_eval(lhs);
            let r = normalize_eval(rhs);
            matches!((&l, &r), (EvalVal::Str(a), EvalVal::Str(b)) if a.starts_with(b.as_ref()))
        }
        CmpOp::EndsWith => {
            let l = normalize_eval(lhs);
            let r = normalize_eval(rhs);
            matches!((&l, &r), (EvalVal::Str(a), EvalVal::Str(b)) if a.ends_with(b.as_ref()))
        }
        CmpOp::Matches => {
            let l = normalize_eval(lhs);
            let EvalVal::Str(haystack) = l else {
                return false;
            };
            if let Some(re) = compiled_regex {
                return re.is_match(haystack.as_ref());
            }
            let r = normalize_eval(rhs);
            let EvalVal::Str(pattern) = r else {
                return false;
            };
            Regex::new(pattern.as_ref()).is_ok_and(|re| re.is_match(haystack.as_ref()))
        }
        CmpOp::In => match rhs {
            EvalVal::List(items) => items.iter().any(|item| vals_equal(lhs, item)),
            EvalVal::Json(Value::Array(items)) => items.iter().any(|item| {
                let ev = EvalVal::Json(item);
                vals_equal(lhs, &ev)
            }),
            EvalVal::Str(haystack) => {
                let l = normalize_eval(lhs);
                matches!(l, EvalVal::Str(needle) if haystack.contains(needle.as_ref()))
            }
            _ => false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashMap;

    fn base_ctx() -> ExecutionContext {
        ExecutionContext {
            method: "GET".to_string(),
            path: "/users/unknown".to_string(),
            query: String::new(),
            headers: HashMap::new(),
            body: None,
            client_ip: "127.0.0.1".to_string(),
            path_params: HashMap::new(),
        }
    }

    #[test]
    fn test_config_molock_yaml_conditions() {
        // 1. id == 'unknown'
        let c1 = CompiledCondition::compile("id == 'unknown'").unwrap();
        let mut ctx = base_ctx();
        ctx.path_params
            .insert("id".to_string(), "unknown".to_string());
        assert!(c1.evaluate(&ctx, 0, None));
        ctx.path_params.insert("id".to_string(), "123".to_string());
        assert!(!c1.evaluate(&ctx, 0, None));

        // 2. headers.authorization == 'Bearer valid-token'
        let c2 =
            CompiledCondition::compile("headers.authorization == 'Bearer valid-token'").unwrap();
        assert!(!c2.evaluate(&ctx, 0, None));
        ctx.headers.insert(
            "authorization".to_string(),
            "Bearer valid-token".to_string(),
        );
        assert!(c2.evaluate(&ctx, 0, None));

        // 3. query.page != null and query.page < 1
        let c3 = CompiledCondition::compile("query.page != null and query.page < 1").unwrap();
        assert!(!c3.evaluate(&ctx, 0, None));
        ctx.query = "page=0".to_string();
        assert!(c3.evaluate(&ctx, 0, None));
        ctx.query = "page=-2".to_string();
        assert!(c3.evaluate(&ctx, 0, None));
        ctx.query = "page=1".to_string();
        assert!(!c3.evaluate(&ctx, 0, None));
        ctx.query = "page=abc".to_string();
        assert!(!c3.evaluate(&ctx, 0, None));

        // 4. body.order_items == null or body.order_items.length == 0
        let c4 =
            CompiledCondition::compile("body.order_items == null or body.order_items.length == 0")
                .unwrap();
        assert!(c4.uses_body());
        assert!(c4.evaluate(&ctx, 0, None));
        assert!(c4.evaluate(&ctx, 0, Some(&json!({}))));
        assert!(c4.evaluate(&ctx, 0, Some(&json!({"order_items": null}))));
        assert!(c4.evaluate(&ctx, 0, Some(&json!({"order_items": []}))));
        assert!(!c4.evaluate(&ctx, 0, Some(&json!({"order_items": [{"sku": "A"}]}))));

        // 5. request_count > 2 / request_count > 5
        let c5 = CompiledCondition::compile("request_count > 2").unwrap();
        assert!(!c5.uses_body());
        assert!(!c5.evaluate(&ctx, 2, None));
        assert!(c5.evaluate(&ctx, 3, None));
    }

    #[test]
    fn test_boolean_grouping_operators_and_nested_body_indexing() {
        let mut ctx = base_ctx();
        ctx.method = "POST".to_string();
        ctx.path = "/v2/orders/42".to_string();
        ctx.path_params.insert("id".to_string(), "42".to_string());
        ctx.headers
            .insert("x-role".to_string(), "admin-user".to_string());

        let body = json!({
            "items": [
                { "qty": 3, "tag": "vip-order" }
            ],
            "flags": ["urgent", "insured"]
        });

        let c_group = CompiledCondition::compile(
            "(params.id == '42' || params.id == '99') && !(client_ip != '127.0.0.1')",
        )
        .unwrap();
        assert!(c_group.evaluate(&ctx, 1, Some(&body)));

        let c_nested = CompiledCondition::compile(
            "body.items[0].qty >= 2 and method in ['POST', 'PUT'] and path starts_with '/v2/' and headers['x-role'] contains 'admin' and body.items[0].tag ends_with 'order' and path matches '^/v2/orders/[0-9]+$'",
        )
        .unwrap();
        assert!(c_nested.evaluate(&ctx, 1, Some(&body)));

        let c_not_in = CompiledCondition::compile("method in ['DELETE', 'PATCH']").unwrap();
        assert!(!c_not_in.evaluate(&ctx, 1, Some(&body)));
    }

    #[test]
    fn test_invalid_condition_syntax_and_regex_rejected() {
        for bad in [
            "",
            "request_count ?? 3",
            "id == 'unclosed",
            "(a == 1",
            "== 5",
            "path matches '['",
            "a & b",
            "a | b",
            "path == \"unclosed\\",
            "body.[0]",
            "body[abc]",
            "body[-1]",
            "[1, 2",
            "a == 1 trailing",
            "-true",
        ] {
            assert!(
                CompiledCondition::compile(bad).is_err(),
                "Expected error for condition '{bad}'"
            );
        }
    }

    #[test]
    fn test_extended_operators_types_escapes_and_lengths() {
        let mut ctx = base_ctx();
        ctx.method = "PUT".to_string();
        ctx.path = "/items/42".to_string();
        ctx.headers
            .insert("X-Custom".to_string(), "line1\nline2".to_string());
        ctx.query = "score=-1.5&mode=fast".to_string();
        let body = json!({
            "active": true,
            "ratio": -1.5,
            "count": 4,
            "tags": ["alpha", "beta"],
            "meta": {"a": 1, "b": 2},
            "empty_list": []
        });

        // Escapes & negative float comparisons
        assert!(
            CompiledCondition::compile("headers['x-custom'] == \"line1\\nline2\" and query.score == -1.5 and body.ratio <= -1.0 and body.ratio < 0")
                .unwrap()
                .evaluate(&ctx, 1, Some(&body))
        );

        // Collection contains / in, object/string length, and relational bounds
        assert!(
            CompiledCondition::compile("body.tags contains 'alpha' and 'beta' in body.tags and 'fas' in query.mode and body.meta.length == 2 and headers.length == 1 and method.length == 3 and body.count <= 4 and body.count > 3")
                .unwrap()
                .evaluate(&ctx, 1, Some(&body))
        );

        // Truthiness of bare values
        assert!(CompiledCondition::compile(
            "body.active and body.tags and body.meta and not body.empty_list and not body.missing"
        )
        .unwrap()
        .evaluate(&ctx, 1, Some(&body)));
    }
}
