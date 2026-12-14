//! k8slabfile 문자열 안의 자리표시자를 값으로 바꾼다.
//!
//! - `{이름}`: `[vars]`의 값
//! - `{이름[a..b]}`: 문자열 값의 a번째부터 b번째 글자까지(0부터 센다). b가 길이를 넘으면 끝까지다
//! - `{i}`: `count`가 있는 노드에서 몇 번째 노드인지(1부터)
//!
//! 문자열 안의 `{`는 항상 자리표시자의 시작이다. 그 밖의 식(계산, 조건)은 두지 않는다.

use std::collections::HashMap;

/// `[vars]`의 값. 정수와 문자열만 둔다
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Var {
    Int(i64),
    Str(String),
}

/// 자리표시자를 바꿀 때 보는 값들
pub struct Scope<'a> {
    pub vars: &'a HashMap<String, Var>,
    /// `count`가 있는 노드에서 몇 번째인지
    pub i: Option<i64>,
}

/// 문자열의 자리표시자를 모두 값으로 바꾼다
pub fn expand(s: &str, scope: &Scope) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let close = after
            .find('}')
            .ok_or_else(|| format!("{s:?}: {{ has no matching }}"))?;
        out.push_str(&one(&after[..close], scope).map_err(|e| format!("{s:?}: {e}"))?);
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// 자리표시자를 바꾼 뒤 정수로 읽는다(`ssh_port = "6010{i}"`). 10진수 숫자(앞에 - 가능)만 받는다
pub fn expand_int(s: &str, scope: &Scope) -> Result<i64, String> {
    let v = expand(s, scope)?;
    let digits = v.strip_prefix('-').unwrap_or(&v);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("{s:?} expands to {v:?}, which is not an integer"));
    }
    v.parse()
        .map_err(|_| format!("{s:?} expands to {v:?}, which is too large"))
}

fn one(inner: &str, scope: &Scope) -> Result<String, String> {
    let (name, range) = match inner.split_once('[') {
        None => (inner, None),
        Some((n, r)) => {
            let r = r.strip_suffix(']').ok_or("[ has no matching ]")?;
            let (a, b) = r
                .split_once("..")
                .ok_or("a slice must look like [start..end]")?;
            let num = |t: &str| {
                t.trim()
                    .parse::<usize>()
                    .map_err(|_| format!("slice bound {t:?} is not an integer of 0 or more"))
            };
            (n, Some((num(a)?, num(b)?)))
        }
    };
    let name = name.trim();
    if name != "i" && !valid_name(name) {
        return Err(format!(
            "{{{inner}}} is not a placeholder; k8slabfile strings cannot contain a literal {{"
        ));
    }
    let value = if name == "i" {
        Var::Int(scope.i.ok_or("{i} can only be used in a node with count")?)
    } else {
        scope
            .vars
            .get(name)
            .cloned()
            .ok_or_else(|| format!("{name} is not defined in [vars]"))?
    };
    match (value, range) {
        (Var::Int(n), None) => Ok(n.to_string()),
        (Var::Str(s), None) => Ok(s),
        (Var::Str(s), Some((a, b))) => slice(&s, a, b),
        (Var::Int(_), Some(_)) => Err(format!("{name}: cannot slice an integer")),
    }
}

/// a번째부터 b번째 글자까지(0부터 센다). b가 길이를 넘으면 끝까지이고 b가 a보다 작으면 빈 문자열이다
pub fn slice(s: &str, a: usize, b: usize) -> Result<String, String> {
    let c: Vec<char> = s.chars().collect();
    if a > c.len() {
        let n = c.len();
        let unit = if n == 1 { "character" } else { "characters" };
        return Err(format!(
            "cannot slice {s:?} from index {a}: it has {n} {unit}"
        ));
    }
    let end = b.saturating_add(1).min(c.len());
    Ok(if end <= a {
        String::new()
    } else {
        c[a..end].iter().collect()
    })
}

/// `[vars]`의 이름으로 사용할 수 있는지. `i`는 `count`의 순번이라 사용할 수 없다
pub fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    name != "i"
        && c.next()
            .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars() -> HashMap<String, Var> {
        [
            ("k8s_V".to_string(), Var::Str("1.35.0-1.1".into())),
            ("N".to_string(), Var::Int(3)),
        ]
        .into()
    }

    #[test]
    fn expands_names_slices_and_index() {
        let v = vars();
        let s = Scope {
            vars: &v,
            i: Some(2),
        };
        assert_eq!(
            expand("w{i}-k8s-{k8s_V[0..5]}", &s).unwrap(),
            "w2-k8s-1.35.0"
        );
        assert_eq!(expand("{k8s_V[0..3]}", &s).unwrap(), "1.35");
        assert_eq!(expand("{k8s_V[0..99]}", &s).unwrap(), "1.35.0-1.1");
        assert_eq!(expand("{ N }", &s).unwrap(), "3");
        assert_eq!(
            expand("$PATH:/usr/local/bin", &s).unwrap(),
            "$PATH:/usr/local/bin"
        );
        assert_eq!(expand_int("6010{i}", &s).unwrap(), 60102);
    }

    #[test]
    fn reports_errors() {
        let v = vars();
        let no_i = Scope { vars: &v, i: None };
        assert!(expand("{i}", &no_i).unwrap_err().contains("count"));
        assert!(expand("{M}", &no_i).unwrap_err().contains("M"));
        assert!(expand("{N[0..1]}", &no_i).unwrap_err().contains("integer"));
        assert!(expand("{k8s_V", &no_i).is_err());
        assert!(expand("{k8s_V[0-5]}", &no_i).is_err());
        assert!(expand_int("{k8s_V}", &no_i).is_err());
        assert!(!valid_name("i") && !valid_name("1a") && valid_name("k8s_V"));
    }
}
