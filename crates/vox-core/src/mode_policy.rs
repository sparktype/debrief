// 음소거·모드·도우미 토글과 볼륨 상한 정책
use crate::configuration::VoxConfiguration;
use crate::speech_lane::SpeechLane;
use crate::speech_request::SpeechPriority;

pub struct ModePolicy;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeechSuppression {
    Muted,
    SessionMuted,
    CompanionDisabled,
    Mode,
    Invalid,
    DaemonStopping,
}

impl ModePolicy {
    /// 요청 단위 판정. 세션별 음소거에 걸린 세션의 발화는 모든 레인·결정 대기까지 버린다.
    pub fn admit_request(
        request: &crate::speech_request::SpeechRequest,
        configuration: &VoxConfiguration,
    ) -> Option<f64> {
        Self::admit_request_with_reason(request, configuration).ok()
    }

    pub fn admit_request_with_reason(
        request: &crate::speech_request::SpeechRequest,
        configuration: &VoxConfiguration,
    ) -> Result<f64, SpeechSuppression> {
        if configuration.muted {
            return Err(SpeechSuppression::Muted);
        }
        if request
            .session
            .as_ref()
            .is_some_and(|id| configuration.muted_sessions.contains(id))
        {
            return Err(SpeechSuppression::SessionMuted);
        }
        Self::admit_with_reason(
            request.priority,
            request.lane,
            request.envelope.volume,
            configuration,
            request.decision,
        )
    }

    /// 재생 가능한 게인을 돌려주거나, 요청을 버려야 하면 `None`을 돌려준다.
    pub fn admit(
        priority: SpeechPriority,
        lane: SpeechLane,
        requested_volume: f64,
        configuration: &VoxConfiguration,
        decision: bool,
    ) -> Option<f64> {
        Self::admit_with_reason(priority, lane, requested_volume, configuration, decision).ok()
    }

    fn admit_with_reason(
        priority: SpeechPriority,
        lane: SpeechLane,
        requested_volume: f64,
        configuration: &VoxConfiguration,
        decision: bool,
    ) -> Result<f64, SpeechSuppression> {
        if configuration.muted {
            return Err(SpeechSuppression::Muted);
        }
        if !requested_volume.is_finite() {
            return Err(SpeechSuppression::Invalid);
        }

        // 결정 대기는 main에서만 인정한다 — 서브에이전트는 사용자에게 브리핑하지 않는다.
        if decision && matches!(priority, SpeechPriority::Main) {
            return Ok(requested_volume.clamp(0.0, 1.0));
        }

        if matches!(lane, SpeechLane::Companion) && !configuration.companion_enabled {
            return Err(SpeechSuppression::CompanionDisabled);
        }

        if matches!(priority, SpeechPriority::Subagent) {
            use crate::configuration::VoxMode;
            match configuration.mode {
                VoxMode::Focus | VoxMode::Quiet | VoxMode::Night => {
                    return Err(SpeechSuppression::Mode)
                }
                VoxMode::Normal | VoxMode::Verbose => {}
            }
        }

        let ceiling = configuration
            .volume_ceilings
            .get(configuration.mode.as_str())
            .copied()
            .or_else(|| {
                VoxConfiguration::default_volume_ceilings()
                    .get(configuration.mode.as_str())
                    .copied()
            })
            .unwrap_or(1.0);

        Ok(requested_volume
            .clamp(0.0, 1.0)
            .min(ceiling.clamp(0.0, 1.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::configuration::VoxMode;

    fn config(mode: VoxMode, muted: bool) -> VoxConfiguration {
        VoxConfiguration {
            mode,
            muted,
            ..Default::default()
        }
    }

    #[test]
    fn night_caps_main_and_rejects_subagent() {
        let configuration = config(VoxMode::Night, false);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.9,
                &configuration,
                false
            ),
            Some(0.20)
        );
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Subagent,
                SpeechLane::Companion,
                0.1,
                &configuration,
                false
            ),
            None
        );
    }

    #[test]
    fn mute_rejects_everything() {
        let configuration = config(VoxMode::Verbose, true);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.8,
                &configuration,
                false
            ),
            None
        );
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Subagent,
                SpeechLane::Companion,
                0.8,
                &configuration,
                false
            ),
            None
        );
    }

    #[test]
    fn focused_modes_reject_subagents() {
        for mode in [VoxMode::Focus, VoxMode::Quiet, VoxMode::Night] {
            let configuration = config(mode, false);
            assert_eq!(
                ModePolicy::admit(
                    SpeechPriority::Subagent,
                    SpeechLane::Companion,
                    0.1,
                    &configuration,
                    false
                ),
                None
            );
            assert!(ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.5,
                &configuration,
                false
            )
            .is_some());
        }
    }

    #[test]
    fn verbose_admits_subagents_and_clamps_gain() {
        let configuration = config(VoxMode::Verbose, false);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Subagent,
                SpeechLane::Companion,
                0.7,
                &configuration,
                false
            ),
            Some(0.7)
        );
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                1.5,
                &configuration,
                false
            ),
            Some(1.0)
        );
    }

    #[test]
    fn quiet_ceilings_main_gain() {
        let configuration = config(VoxMode::Quiet, false);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                1.0,
                &configuration,
                false
            ),
            Some(0.45)
        );
    }

    #[test]
    fn companion_disabled_rejects_companion_lane_only() {
        let configuration = VoxConfiguration {
            mode: VoxMode::Normal,
            muted: false,
            companion_enabled: false,
            ..Default::default()
        };
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.8,
                &configuration,
                false
            ),
            None
        );
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Work,
                0.8,
                &configuration,
                false
            ),
            Some(0.8)
        );
    }

    #[test]
    fn decision_ignores_ceiling_companion_off_and_mode_but_not_mute() {
        let night = VoxConfiguration {
            mode: VoxMode::Night,
            companion_enabled: false,
            ..Default::default()
        };
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.9,
                &night,
                true
            ),
            Some(0.9)
        );
        let quiet = config(VoxMode::Quiet, false);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                1.5,
                &quiet,
                true
            ),
            Some(1.0)
        );
        let muted = config(VoxMode::Normal, true);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Main,
                SpeechLane::Companion,
                0.9,
                &muted,
                true
            ),
            None
        );
    }

    #[test]
    fn decision_on_subagent_is_ignored() {
        let focus = config(VoxMode::Focus, false);
        assert_eq!(
            ModePolicy::admit(
                SpeechPriority::Subagent,
                SpeechLane::Work,
                0.9,
                &focus,
                true
            ),
            None
        );
    }

    #[test]
    fn session_mute_drops_only_that_sessions_requests() {
        use crate::speech_emotion::SpeechEmotion;
        use crate::speech_envelope::SpeechEnvelope;
        use crate::speech_request::SpeechRequest;
        let request = |session: Option<&str>, decision: bool| SpeechRequest {
            envelope: SpeechEnvelope {
                v: 1,
                text: "t".into(),
                voice: "F1".into(),
                speed: 1.0,
                volume: 0.5,
            },
            priority: SpeechPriority::Main,
            lane: SpeechLane::Companion,
            emotion: SpeechEmotion::Neutral,
            tone: None,
            agent_type: None,
            decision,
            cue: None,
            replayed: false,
            session: session.map(str::to_string),
        };
        let configuration = VoxConfiguration {
            muted_sessions: vec!["a".to_string()],
            ..Default::default()
        };
        assert_eq!(
            ModePolicy::admit_request(&request(Some("a"), false), &configuration),
            None
        );
        assert_eq!(
            ModePolicy::admit_request(&request(Some("a"), true), &configuration),
            None,
            "결정 대기도 막는다"
        );
        assert_eq!(
            ModePolicy::admit_request(&request(Some("b"), false), &configuration),
            Some(0.5)
        );
        assert_eq!(
            ModePolicy::admit_request(&request(None, false), &configuration),
            Some(0.5),
            "세션 없는 발화는 그대로"
        );
    }
}
