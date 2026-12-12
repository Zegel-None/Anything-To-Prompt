//! Lightweight zero-dependency sensitive secret scanner & redactor (P1-4).
//!
//! Neutralizes API keys, PEM private keys, JWTs, AWS access keys, GitHub tokens, Bearer headers,
//! and inline `secret`/`password`/`token` key-value pairs before text leaves into prompts or ledgers.

const KEYWORD_PREFIXES: &[&str] = &[
    "private_key",
    "access_token",
    "refresh_token",
    "client_secret",
    "bearer_token",
    "session_token",
    "auth_token",
    "secret_key",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "secret",
];

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b'+' | b'=')
}

fn is_aws_alnum(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}

fn is_b64url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')
}

fn scan_token_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_token_char(bytes[end]) {
        end += 1;
    }
    end
}

fn try_match_jwt(bytes: &[u8], i: usize) -> Option<usize> {
    if i + 26 >= bytes.len() || !bytes[i..].starts_with(b"eyJ") {
        return None;
    }
    if i > 0 && is_b64url_char(bytes[i - 1]) {
        return None;
    }
    let mut p = i;
    let mut seg_lens = [0usize; 3];
    for (seg_idx, slen) in seg_lens.iter_mut().enumerate() {
        let start = p;
        while p < bytes.len() && is_b64url_char(bytes[p]) {
            p += 1;
        }
        *slen = p - start;
        if *slen < 8 {
            return None;
        }
        if seg_idx < 2 {
            if p >= bytes.len() || bytes[p] != b'.' {
                return None;
            }
            p += 1;
        }
    }
    Some(p)
}

fn try_match_inline_kv_secret(s: &str, i: usize) -> Option<(usize, String)> {
    let bytes = s.as_bytes();
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return None;
    }
    let prefix_bytes = &bytes[i..bytes.len().min(i + 24)];
    let matched_kw = KEYWORD_PREFIXES.iter().find(|&&kw| {
        prefix_bytes.len() >= kw.len()
            && prefix_bytes[..kw.len()].eq_ignore_ascii_case(kw.as_bytes())
    })?;
    let mut p = i + matched_kw.len();
    let key_close_quote = if p < bytes.len() && matches!(bytes[p], b'"' | b'\'') {
        let q = bytes[p] as char;
        p += 1;
        Some(q)
    } else {
        None
    };
    while p < bytes.len() && bytes[p] == b' ' {
        p += 1;
    }
    if p >= bytes.len() || !matches!(bytes[p], b'=' | b':') {
        return None;
    }
    let sep = bytes[p] as char;
    p += 1;
    while p < bytes.len() && bytes[p] == b' ' {
        p += 1;
    }
    let quote = if p < bytes.len() && matches!(bytes[p], b'"' | b'\'') {
        let q = bytes[p] as char;
        p += 1;
        Some(q)
    } else {
        None
    };
    let val_start = p;
    while p < bytes.len() {
        let b = bytes[p];
        if let Some(q) = quote {
            if b as char == q {
                break;
            }
            if matches!(b, b'\r' | b'\n') {
                return None;
            }
            p += 1;
        } else {
            if b.is_ascii_whitespace() || matches!(b, b',' | b';' | b')' | b']' | b'}') {
                break;
            }
            p += 1;
        }
    }
    let val = s[val_start..p].trim();
    if val.len() < 6 || val.starts_with("[REDACTED") {
        return None;
    }
    let consume_end = if quote.is_some() && p < bytes.len() {
        p + 1
    } else {
        p
    };
    let original_key = &s[i..i + matched_kw.len()];
    let kq = key_close_quote.map(|c| c.to_string()).unwrap_or_default();
    let replacement = if let Some(q) = quote {
        format!("{original_key}{kq}{sep}{q}[REDACTED]{q}")
    } else {
        format!("{original_key}{kq}{sep}[REDACTED]")
    };
    Some((consume_end, replacement))
}

fn try_match_url_userinfo(bytes: &[u8], i: usize) -> Option<(usize, &'static str)> {
    if !bytes[i..].starts_with(b"://") {
        return None;
    }
    let start = i + 3;
    let mut p = start;
    let mut colon_pos = None;
    let mut at_pos = None;
    while p < bytes.len() && p - start < 256 {
        let b = bytes[p];
        if b.is_ascii_whitespace() || matches!(b, b'/' | b'?' | b'#' | b'"' | b'\'' | b'<' | b'>') {
            break;
        }
        if b == b':' && colon_pos.is_none() {
            colon_pos = Some(p);
        } else if b == b'@' {
            at_pos = Some(p);
            break;
        }
        p += 1;
    }
    let c = colon_pos?;
    let a = at_pos?;
    if c > start && a > c + 1 {
        Some((a + 1, "://[REDACTED_CREDENTIALS]@"))
    } else {
        None
    }
}

/// Redacts secrets, tokens, private keys, and inline credential assignments from `raw`.
pub fn redact_sensitive_text(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0usize;

    while i < raw.len() {
        // Skip multibyte UTF-8 scalar boundaries quickly without allocating
        if !raw.is_char_boundary(i) {
            i += 1;
            continue;
        }
        let rest = &raw[i..];

        // 1. PEM private key blocks (byte-safe prefix window avoids UTF-8 boundary panic)
        if rest.starts_with("-----BEGIN ")
            && bytes[i..bytes.len().min(i + 64)]
                .windows(b"PRIVATE KEY-----".len())
                .any(|w| w == b"PRIVATE KEY-----")
        {
            if let Some(end_idx) = rest.find("PRIVATE KEY-----") {
                let search_after = end_idx + "PRIVATE KEY-----".len();
                if let Some(tail_rel) = rest[search_after..].find("-----END ") {
                    let end_marker = search_after + tail_rel;
                    if let Some(final_dashes) = rest[end_marker..].find("-----") {
                        // Advance past the closing "-----END ... PRIVATE KEY-----"
                        let after_end_kw = end_marker + final_dashes + 5;
                        let block_end = rest[after_end_kw..]
                            .find("-----")
                            .map(|n| after_end_kw + n + 5)
                            .unwrap_or(rest.len());
                        out.push_str("[REDACTED_PRIVATE_KEY]");
                        i += block_end;
                        continue;
                    }
                }
            }
            out.push_str("[REDACTED_PRIVATE_KEY]");
            break;
        }

        // 2. JWT three-segment base64url strings
        if let Some(jwt_end) = try_match_jwt(bytes, i) {
            out.push_str("[REDACTED_JWT]");
            i = jwt_end;
            continue;
        }

        // 3. AWS Access Key ID (`AKIA` + 16 upper-alnum chars)
        if rest.starts_with("AKIA")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && bytes.get(i + 4..i + 20).is_some_and(|s| s.iter().all(|&b| is_aws_alnum(b)))
        {
            out.push_str("[REDACTED_AWS_KEY]");
            i += 20;
            continue;
        }

        // 4. GitHub PATs / OAuth tokens
        let gh_matched = ["github_pat_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_"]
            .iter()
            .find(|&&pfx| rest.starts_with(pfx));
        if let Some(pfx) = gh_matched {
            if i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
                let mut end = i + pfx.len();
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
                {
                    end += 1;
                }
                if end - i >= 20 {
                    out.push_str("[REDACTED_TOKEN]");
                    i = end;
                    continue;
                }
            }
        }

        // 5. OpenAI / Anthropic `sk-` / `sk-ant-` / `sk-proj-` API keys
        if rest.starts_with("sk-")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let end = scan_token_end(bytes, i + 3);
            if end - i >= 20 {
                out.push_str("[REDACTED_API_KEY]");
                i = end;
                continue;
            }
        }

        // 5b. Google `AIza...`, Slack `xox*-...`, HuggingFace `hf_...` tokens
        if rest.starts_with("AIza")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let end = scan_token_end(bytes, i + 4);
            if end - i >= 34 {
                out.push_str("[REDACTED_API_KEY]");
                i = end;
                continue;
            }
        }
        if (rest.starts_with("xoxb-")
            || rest.starts_with("xoxp-")
            || rest.starts_with("xoxa-")
            || rest.starts_with("xoxr-")
            || rest.starts_with("xoxs-"))
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let end = scan_token_end(bytes, i + 5);
            if end - i >= 18 {
                out.push_str("[REDACTED_TOKEN]");
                i = end;
                continue;
            }
        }
        if rest.starts_with("hf_")
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let end = scan_token_end(bytes, i + 3);
            if end - i >= 23 {
                out.push_str("[REDACTED_TOKEN]");
                i = end;
                continue;
            }
        }

        // 6. `Bearer <token>` authorization headers (case-insensitive)
        if rest
            .get(..7)
            .is_some_and(|pfx| pfx.eq_ignore_ascii_case("bearer "))
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            let tok_start = i + 7;
            let end = scan_token_end(bytes, tok_start);
            if end - tok_start >= 16 && !raw[tok_start..end].starts_with("[REDACTED") {
                out.push_str(&raw[i..tok_start]);
                out.push_str("[REDACTED_TOKEN]");
                i = end;
                continue;
            }
        }

        // 6b. URL embedded credentials `://user:pass@host`
        if let Some((cred_end, rep)) = try_match_url_userinfo(bytes, i) {
            out.push_str(rep);
            i = cred_end;
            continue;
        }

        // 7. Inline `password=...` / `api_key=...` / `secret_key:...`
        if let Some((consume_end, replacement)) = try_match_inline_kv_secret(raw, i) {
            out.push_str(&replacement);
            i = consume_end;
            continue;
        }

        let ch = rest.chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_api_keys_tokens_jwts_aws_and_inline_secrets_without_mangling_normal_text() {
        let sk_fake = ["sk-proj-", "AbCdEfGhIjKlMnOpQrStUvWxYz123456"].concat();
        let gh_fake = ["ghp_", "0123456789abcdefghijklmnopqrstuvwxyz"].concat();
        let aws_fake = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        let jwt_fake = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
        let pem_fake = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSj\n-----END PRIVATE KEY-----";

        let input = format!(
            "请修复按钮样式，key={sk_fake}，gh={gh_fake}，aws={aws_fake}，Authorization: Bearer secretToken1234567890，jwt={jwt_fake}，password=\"hunter2pass\"，pem:\n{pem_fake}"
        );
        let cleaned = redact_sensitive_text(&input);

        assert!(!cleaned.contains(&sk_fake));
        assert!(!cleaned.contains(&gh_fake));
        assert!(!cleaned.contains(&aws_fake));
        assert!(!cleaned.contains(jwt_fake));
        assert!(!cleaned.contains("hunter2pass"));
        assert!(!cleaned.contains("MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSj"));
        assert!(cleaned.contains("[REDACTED_API_KEY]"));
        assert!(cleaned.contains("[REDACTED_TOKEN]"));
        assert!(cleaned.contains("[REDACTED_AWS_KEY]"));
        assert!(cleaned.contains("[REDACTED_JWT]"));
        assert!(cleaned.contains("password=\"[REDACTED]\""));
        assert!(cleaned.contains("[REDACTED_PRIVATE_KEY]"));
        assert!(cleaned.contains("请修复按钮样式"));

        let safe = "Button \"提交订单\" rect=(10,20,120x36) url=https://localhost:3000/api/items";
        assert_eq!(redact_sensitive_text(safe), safe);
    }

    #[test]
    fn redacts_json_secrets_urls_provider_tokens_and_handles_cjk_pem_without_panicking() {
        let json_payload = r#"{"password": "myJsonPassword99", "api_key": "value123456", "secret": "topSecretVal1"}"#;
        let cleaned_json = redact_sensitive_text(json_payload);
        assert!(!cleaned_json.contains("myJsonPassword99"));
        assert!(!cleaned_json.contains("value123456"));
        assert!(!cleaned_json.contains("topSecretVal1"));

        let url_and_tokens = format!(
            "url=https://admin:superPass42@db.example.com/prod {} {} {}",
            ["AIza", "SyA1234567890abcdefghijklmnopqrstuv"].concat(),
            ["xoxb-", "1234567890-abcdef123456"].concat(),
            ["hf_", "AbCdEfGhIjKlMnOpQrStUvWxYz"].concat(),
        );
        let cleaned_tokens = redact_sensitive_text(&url_and_tokens);
        assert!(!cleaned_tokens.contains("superPass42"));
        assert!(!cleaned_tokens.contains("SyA1234567890"));
        assert!(!cleaned_tokens.contains("abcdef123456"));
        assert!(!cleaned_tokens.contains("AbCdEfGhIjKlMnOpQrStUvWxYz"));
        assert!(cleaned_tokens.contains("://[REDACTED_CREDENTIALS]@db.example.com/prod"));

        // Ensure byte index 64 falling inside a 3-byte CJK character never panics
        let cjk_pem = format!("-----BEGIN {}PRIVATE KEY-----", "中".repeat(25));
        let _ = redact_sensitive_text(&cjk_pem);
    }
}
