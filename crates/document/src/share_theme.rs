use serde::{Deserialize, Serialize};

pub const MAX_CSS: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShareTheme {
    pub css: String,
    pub doc_font: Option<String>,
    pub code_font: Option<String>,
    pub body_size: f32,
}

impl ShareTheme {
    pub fn valid(&self) -> bool {
        self.css.len() <= MAX_CSS
            && (12. ..=28.).contains(&self.body_size)
            && [&self.doc_font, &self.code_font].into_iter().flatten()
                .all(|font| font.len() <= 512 && !font.chars().any(char::is_control))
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn hash(&self) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(serde_json::to_vec(self).expect("share theme serializes")))
    }
}
