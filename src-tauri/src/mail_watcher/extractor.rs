//! Pure OTP extraction and sender filtering logic.

use std::sync::OnceLock;

use regex::Regex;

use super::config::OtpFilterRules;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtpExtractOutcome {
    pub code: String,
    pub matched_by: String,
    pub service: String,
}

const CONTEXT_KEYWORDS: &[&str] = &[
    "验证码",
    "动态码",
    "安全码",
    "校验码",
    "动态口令",
    "确认码",
    "一次性密码",
    "verification code",
    "security code",
    "login code",
    "auth code",
    "confirmation code",
    "passcode",
    "one-time",
    "otp",
    "2fa",
    "verify your",
];

fn targeted_otp_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:验证码|动态码|安全码|校验码|动态口令|确认码|一次性密码|verification\s*code|security\s*code|login\s*code|auth\s*code|confirmation\s*code|passcode|one-time\s*(?:password|code)|otp)\s*(?:is|for|为|是|:|：)?\s*[:：]?\s*([A-Za-z0-9]{4,8})\b",
        )
        .expect("valid targeted OTP regex")
    })
}

fn token_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b([A-Za-z0-9]{4,8})\b").expect("valid token regex"))
}

fn bracket_service_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[【\[]([^】\]]{2,32})[】\]]").expect("valid bracket regex"))
}

fn email_domain_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"@([A-Za-z0-9.-]+)").expect("valid domain regex"))
}

fn sender_matches_allowlist(sender: &str, allowlist: &[String]) -> bool {
    if allowlist.is_empty() {
        return true;
    }
    let sender_lower = sender.to_lowercase();
    allowlist.iter().any(|pattern| {
        let trimmed = pattern.trim();
        !trimmed.is_empty() && sender_lower.contains(&trimmed.to_lowercase())
    })
}

fn is_plausible_otp_token(
    token: &str,
    full_text: &str,
    match_start: usize,
    match_end: usize,
) -> bool {
    if token.len() < 4 || token.len() > 8 {
        return false;
    }
    // Require at least one digit so plain words ("code", "here", "user") never match.
    if !token.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    // Reject obvious 4-digit calendar years (1990..=2099).
    if token.len() == 4 {
        if let Ok(year) = token.parse::<u32>() {
            if (1990..=2099).contains(&year) {
                return false;
            }
        }
    }
    // Reject currency prefixes/suffixes right next to the candidate.
    let before = &full_text[..match_start];
    if before.ends_with('$')
        || before.ends_with('¥')
        || before.ends_with('€')
        || before.ends_with('#')
    {
        return false;
    }
    let after = &full_text[match_end..];
    if after.starts_with("元")
        || after.starts_with("美元")
        || after.starts_with(" USD")
        || after.starts_with(" RMB")
    {
        return false;
    }
    true
}

/// Infer a readable service label from email subject bracket tags, display name, or sender domain.
pub fn infer_service(sender: &str, subject: &str) -> String {
    let trimmed_subject = subject.trim();
    if let Some(caps) = bracket_service_regex().captures(trimmed_subject) {
        if let Some(name) = caps.get(1) {
            let candidate = name.as_str().trim();
            if !candidate.is_empty() {
                return candidate.to_string();
            }
        }
    }

    let trimmed_sender = sender.trim();
    if let Some((display, _)) = trimmed_sender.split_once('<') {
        let cleaned = display.trim().trim_matches('"').trim();
        if !cleaned.is_empty() && !cleaned.contains('@') {
            return cleaned.to_string();
        }
    }

    if let Some(caps) = email_domain_regex().captures(trimmed_sender) {
        if let Some(domain) = caps.get(1) {
            let parts: Vec<&str> = domain.as_str().split('.').collect();
            let core = if parts.len() >= 2 {
                parts[parts.len() - 2]
            } else {
                parts[0]
            };
            if !core.is_empty() {
                let mut chars = core.chars();
                if let Some(first) = chars.next() {
                    return format!("{}{}", first.to_uppercase(), chars.as_str());
                }
            }
        }
    }

    if !trimmed_sender.is_empty() {
        return trimmed_sender.to_string();
    }
    "Email".to_string()
}

pub fn extract_otp(
    sender: &str,
    subject: &str,
    body: &str,
    rules: &OtpFilterRules,
) -> Option<OtpExtractOutcome> {
    if !sender_matches_allowlist(sender, &rules.sender_allowlist) {
        return None;
    }

    let combined = if subject.trim().is_empty() {
        body.to_string()
    } else if body.trim().is_empty() {
        subject.to_string()
    } else {
        format!("{subject}\n{body}")
    };

    let service = infer_service(sender, subject);

    // 1. User custom regexes take priority over built-in patterns.
    for pattern in &rules.custom_regexes {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(re) = Regex::new(trimmed) else {
            continue;
        };
        if let Some(caps) = re.captures(&combined) {
            let captured = caps
                .get(1)
                .or_else(|| caps.get(0))
                .map(|m| m.as_str().trim().to_string())
                .filter(|s| !s.is_empty());
            if let Some(code) = captured {
                return Some(OtpExtractOutcome {
                    code,
                    matched_by: "custom_regex".to_string(),
                    service,
                });
            }
        }
    }

    if !rules.enable_builtin_fallback {
        return None;
    }

    // 2. Built-in generic rules: require OTP context keyword first.
    let lower = combined.to_lowercase();
    if !CONTEXT_KEYWORDS.iter().any(|kw| lower.contains(kw)) {
        return None;
    }

    // 2a. Targeted keyword-adjacent capture.
    for caps in targeted_otp_regex().captures_iter(&combined) {
        if let Some(m) = caps.get(1) {
            let token = m.as_str();
            if is_plausible_otp_token(token, &combined, m.start(), m.end()) {
                return Some(OtpExtractOutcome {
                    code: token.to_string(),
                    matched_by: "builtin_targeted".to_string(),
                    service,
                });
            }
        }
    }

    // 2b. Fallback token scan anywhere in an OTP-keyword message.
    for caps in token_regex().captures_iter(&combined) {
        if let Some(m) = caps.get(1) {
            let token = m.as_str();
            if is_plausible_otp_token(token, &combined, m.start(), m.end()) {
                return Some(OtpExtractOutcome {
                    code: token.to_string(),
                    matched_by: "builtin_fallback".to_string(),
                    service,
                });
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_rules() -> OtpFilterRules {
        OtpFilterRules::default()
    }

    #[test]
    fn extracts_english_verification_code() {
        let res = extract_otp(
            "GitHub <noreply@github.com>",
            "[GitHub] Please verify your device",
            "Verification code: 482910\nExpires in 10 minutes.",
            &default_rules(),
        )
        .expect("should match");
        assert_eq!(res.code, "482910");
        assert_eq!(res.service, "GitHub");
    }

    #[test]
    fn extracts_chinese_bank_code() {
        let res = extract_otp(
            "service@cmbchina.com",
            "【招商银行】安全验证提醒",
            "您的验证码：604318，10分钟内有效，请勿泄露。",
            &default_rules(),
        )
        .expect("should match");
        assert_eq!(res.code, "604318");
        assert_eq!(res.service, "招商银行");
    }

    #[test]
    fn extracts_alphanumeric_code() {
        let res = extract_otp(
            "noreply@example.com",
            "Your login code",
            "Use passcode A7K92M to sign in.",
            &default_rules(),
        )
        .expect("should match");
        assert_eq!(res.code, "A7K92M");
    }

    #[test]
    fn ignores_non_otp_invoice_numbers_and_years() {
        let res = extract_otp(
            "billing@acme.com",
            "Invoice #20250412",
            "Thank you for your payment of $1999 in 2025.",
            &default_rules(),
        );
        assert!(res.is_none());
    }

    #[test]
    fn ignores_years_even_near_keywords() {
        let res = extract_otp(
            "security@acme.com",
            "Security notice 2026",
            "Your verification code for 2026 is 915284.",
            &default_rules(),
        )
        .expect("should skip 2026 and pick 915284");
        assert_eq!(res.code, "915284");
    }

    #[test]
    fn sender_allowlist_filters_unlisted_senders() {
        let rules = OtpFilterRules {
            sender_allowlist: vec!["@github.com".to_string()],
            custom_regexes: Vec::new(),
            enable_builtin_fallback: true,
        };
        assert!(extract_otp(
            "other@spam.com",
            "Verification code: 123456",
            "code 123456",
            &rules,
        )
        .is_none());
        assert!(extract_otp(
            "noreply@github.com",
            "Verification code: 123456",
            "code 123456",
            &rules,
        )
        .is_some());
    }

    #[test]
    fn custom_regex_takes_priority_over_builtin() {
        let rules = OtpFilterRules {
            sender_allowlist: Vec::new(),
            custom_regexes: vec![r"TOKEN-(\d{6})".to_string()],
            enable_builtin_fallback: true,
        };
        let res = extract_otp(
            "bot@service.io",
            "Auth",
            "Verification code 111111 or TOKEN-887766",
            &rules,
        )
        .expect("should match custom");
        assert_eq!(res.code, "887766");
        assert_eq!(res.matched_by, "custom_regex");
    }

    #[test]
    fn can_disable_builtin_fallback() {
        let rules = OtpFilterRules {
            sender_allowlist: Vec::new(),
            custom_regexes: vec![r"MYCODE:(\d{4})".to_string()],
            enable_builtin_fallback: false,
        };
        assert!(extract_otp(
            "noreply@github.com",
            "Verification code: 482910",
            "code 482910",
            &rules,
        )
        .is_none());
    }
}
