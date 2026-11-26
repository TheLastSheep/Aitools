//! Conservative secret detector for clipboard-history sync (`SPEC-018-R11`).
//!
//! The relay wire format has no sensitivity flag, so the sending side — desktop or phone —
//! must drop secrets before they reach the synced [`crate::ClipHistory`]. False positives
//! only keep an entry local; they never lose data.

const TOKEN_PREFIXES: [&str; 10] = [
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "sk-",
    "AIza",
    "npm_",
];
const AWS_PREFIXES: [&str; 2] = ["AKIA", "ASIA"];
const SECRET_KEYS: [&str; 13] = [
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "private_key",
    "密码",
    "口令",
    "验证码",
];

fn token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn is_jwt(word: &str) -> bool {
    let parts: Vec<&str> = word.split('.').collect();
    parts.len() == 3
        && word.starts_with("eyJ")
        && word.len() >= 20
        && parts[..2].iter().all(|p| !p.is_empty())
        && parts.iter().all(|p| p.chars().all(token_char))
}

fn is_vendor_token(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !token_char(c));
    let prefixed = TOKEN_PREFIXES
        .iter()
        .any(|p| word.starts_with(p) && word.len() >= p.len() + 16);
    let aws = AWS_PREFIXES.iter().any(|p| word.starts_with(p))
        && word.len() == 20
        && word
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    (prefixed || aws) && word.chars().all(token_char)
}

fn has_secret_assignment(text: &str) -> bool {
    let lower = text.to_lowercase();
    SECRET_KEYS.iter().any(|key| {
        lower.match_indices(key).any(|(at, _)| {
            lower[at + key.len()..]
                .chars()
                .find(|c| !matches!(c, ' ' | '\t' | '"' | '\''))
                .is_some_and(|c| matches!(c, ':' | '=' | '：'))
        })
    })
}

/// `true` when `text` looks like a credential: a PEM private key, a JWT, a well-known API
/// token shape, or a `password` / `token` / `密码` key followed by `:` or `=`.
#[must_use]
pub fn looks_sensitive(text: &str) -> bool {
    (text.contains("-----BEGIN") && text.contains("PRIVATE KEY"))
        || text
            .split_whitespace()
            .any(|word| is_jwt(word) || is_vendor_token(word))
        || has_secret_assignment(text)
}

#[cfg(test)]
mod tests {
    use super::looks_sensitive;

    #[test]
    fn spec_018_r11_flags_credentials_and_keeps_ordinary_text() {
        for secret in [
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc".to_owned(),
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig_part".to_owned(),
            "token ghp_0123456789abcdefABCDEF here".to_owned(),
            "AKIAABCDEFGHIJKLMNOP".to_owned(),
            "sk-proj-0123456789abcdefghij".to_owned(),
            ["DB_PASS", "WORD", "=", "hunter2"].concat(),
            "\"api_key\": \"x\"".to_owned(),
            "Wi-Fi 密码：12345678".to_owned(),
        ] {
            assert!(looks_sensitive(&secret), "{secret}");
        }
        for plain in [
            "https://example.com/relay?x=1",
            "Meeting at 3pm, bring the password reset doc",
            "sk-short",
            "AKIA is a prefix",
            "{\"a\": 1}",
            "复制这段中文",
        ] {
            assert!(!looks_sensitive(plain), "{plain}");
        }
    }
}
