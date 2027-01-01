//! Chat can describe a local session and navigate to its Settings pane.
//! This module has no account command, network operation or credential input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Account {
    Suno,
    ElevenLabs,
    Meshy,
}

impl Account {
    pub(crate) fn plugin(key: &str) -> Option<Self> {
        Some(match key {
            "suno" => Self::Suno,
            "voice" => Self::ElevenLabs,
            "mesh" => Self::Meshy,
            _ => return None,
        })
    }

    pub(crate) fn settings(self) -> &'static str {
        match self {
            Self::Suno => "creative-suno",
            Self::ElevenLabs => "creative-elevenlabs",
            Self::Meshy => "creative-meshy",
        }
    }

    pub(crate) fn describe(self, allowed: bool) -> String {
        if !allowed {
            return "Browser session status unavailable here. Review Creative tools and access in Settings → Plugins.".into();
        }
        let actions = match self {
            Self::Suno => "Where available, review balance, library and original music requests.",
            Self::ElevenLabs => {
                "Where available, review voices and a single speech take. The local key helper is separate."
            }
            Self::Meshy => {
                "Where available, review recent tasks and a text-to-3D prototype. The local key helper is separate."
            }
        };
        format!(
            "Browser session · {}. Settings → Plugins → Creative tools. {actions} Creation needs verified support, opt-in, a current estimate, sufficient credits and separate approval. Chat has no account access.",
            self.summary()
        )
    }

    pub(crate) fn guidance(self) -> &'static str {
        match self {
            Self::Suno => {
                "Review browser sign-in in Creative tools. You approve the session there. Chat cannot sign in, read your library or start a job."
            }
            _ => {
                "Review browser sign-in in Creative tools. You approve the session there. A local key helper is a separate choice. Chat cannot sign in, read your account or start a job."
            }
        }
    }

    /// The host provides a fixed local summary, never an account identifier,
    /// provider response, token, balance or list of library items.
    pub(crate) fn summary(self) -> String {
        crate::creative_accounts::summary(match self {
            Self::Suno => "suno",
            Self::ElevenLabs => "elevenlabs",
            Self::Meshy => "meshy",
        })
    }

    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "suno" | "suno ai" => Self::Suno,
            "elevenlabs" | "eleven labs" | "voice studio" => Self::ElevenLabs,
            "meshy" | "meshy ai" => Self::Meshy,
            _ => return None,
        })
    }

    /// Additional, exact account questions shared by both desktop shells.
    /// The ordinary plugin grammar also handles capability questions.
    pub(crate) fn question(text: &str) -> Option<Self> {
        let mut name = [
            "am i signed in to ",
            "am i signed into ",
            "am i logged in to ",
            "am i logged into ",
            "am i connected to ",
            "are you connected to ",
            "is my account connected to ",
            "what is the status of ",
            "what is ",
            "show me ",
            "show ",
            "is ",
            "do i have ",
        ]
        .into_iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text);
        let mut matched = name != text;
        name = name
            .strip_prefix("my ")
            .or_else(|| name.strip_prefix("the "))
            .unwrap_or(name);
        for suffix in [
            " right now",
            " here",
            " connected",
            " signed in",
            " logged in",
            " active",
            " enabled",
            " available",
            " ready",
            " status",
            " capabilities",
            " connection",
            " sign-in",
            " sign in",
            " login",
            " session",
            " account",
            " plugin",
            " integration",
        ] {
            if let Some(rest) = name.strip_suffix(suffix) {
                name = rest;
                matched = true;
            }
        }
        if matched { Self::named(name) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::Account::*;

    #[test]
    fn account_questions_have_explicit_subjects_and_no_action_arguments() {
        for (text, expected) in [
            ("am i logged into suno", Suno),
            ("is the eleven labs account connected", ElevenLabs),
            ("my meshy ai sign-in status", Meshy),
            ("show me my suno session", Suno),
        ] {
            assert_eq!(super::Account::question(text), Some(expected));
        }
        for text in [
            "suno",
            "show me my meshy library",
            "make a suno track",
            "am i logged into suno and can you start a job",
            "is meshy connected to my project",
        ] {
            assert_eq!(super::Account::question(text), None);
        }
    }
}
