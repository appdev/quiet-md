//! Account and vault state shared by the native client and the Web settings.

use serde::{Deserialize, Serialize};

pub const API_ORIGIN: &str = "https://api.qynotes.com";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub session_expires_at: Option<u64>,
}

impl Profile {
    pub fn share_author(&self) -> &str {
        let name = self.display_name.trim();
        // Accounts created with just an email have its local part as their display name.
        let Some((prefix, _)) = self.email.split_once('@') else { return "" };
        if name.eq_ignore_ascii_case(prefix) || name.eq_ignore_ascii_case(&self.email) || name.eq_ignore_ascii_case(&self.name)
            || name.chars().count() > 80 || name.chars().any(char::is_control) { "" } else { name }
    }
}

#[cfg(test)]
mod share_author_tests {
    use super::*;

    #[test]
    fn share_author_does_not_prefill_email_identifiers() {
        let mut profile = Profile { email: "fixture123@example.test".into(), name: "other-account-id".into(),
            display_name: "Fixture123".into(), ..Default::default() };
        assert_eq!(profile.share_author(), "");
        profile.display_name = profile.email.clone();
        assert_eq!(profile.share_author(), "");
        profile.display_name = "A public pen name".into();
        assert_eq!(profile.share_author(), "A public pen name");
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub paid: bool,
    #[serde(default)]
    pub quota_bytes: u64,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub quota_expires_at: Option<String>,
    #[serde(default)]
    pub plan_name: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    #[serde(default)]
    pub used_bytes: u64,
    #[serde(default)]
    pub quota_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyState {
    /// 远端尚无密钥也无清单（首次可设置新密码）。
    New,
    /// 远端受密码保护（v2），需要输入数据仓库密钥解锁。
    Locked,
    /// 远端为 v1 桶权限密钥，可直接解锁。
    V1Ready,
    /// 远端有清单但缺失密钥，拒绝覆盖以防丢数据。
    MissingKey,
}

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub uploaded: usize,
    pub downloaded: usize,
    pub deleted_local: usize,
    pub conflicts: usize,
    pub skipped_non_md: usize,
}
