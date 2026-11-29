# debrief

![debrief. 에이전트가 고른 문장을 이 Mac에서 읽습니다. Codex, Claude Code, Grok이 speak로 넘기면 로컬 데몬이 Supertonic 3으로 재생합니다.](docs/images/banner.png)

Apple Silicon Mac에서 Codex, Claude Code, Grok이 고른 문장을 로컬에서 읽어 주는 TTS입니다. 실행 파일 하나가 `LaunchAgent`로 상주하고, 에이전트는 MCP `speak`로만 말합니다.

저장소: [github.com/sparktype/debrief](https://github.com/sparktype/debrief)

## 하는 일

호스트가 `/opt/homebrew/bin/debrief mcp`(소스 빌드는 `~/.local/bin/debrief mcp`)를 짧게 띄웁니다. `speak`는 문장을 검사한 뒤 Unix 소켓으로 넘기고, 상주 프로세스 `debrief daemon`이 Supertonic 3으로 합성해 현재 GUI 세션에서 재생합니다. Claude와 Codex는 시작 훅으로 말하기 규약을 받고, Grok은 스킬과 MCP 도구 설명이 그 규약입니다.

포함되는 것:

- 헤드리스 데몬과 CLI (`status`, `doctor`, `mute`, `session`, `mode`, `companion`, `dnd`, `mic`, `skip`, `replay`, `start`, `stop`)
- MCP `speak`, `install`
- Claude / Codex 훅 (SessionStart, UserPromptSubmit, SubagentStart 컨텍스트 + Stop 고정 문구 알림 + SessionEnd 정리. PermissionRequest 알림은 Claude만 냅니다. Codex는 자동 심사 전에 이 훅이 돌아 실제 승인 대기를 알 수 없으므로 말하지 않습니다. Claude에는 StopFailure, Notification, Elicitation, PermissionDenied, TeammateIdle, TaskCompleted 알림 추가)과 세 호스트용 스킬

범위 밖:

- 음성 인식, 마이크 녹음(사용 중 여부만 `debrief mic`가 읽음), debrief 쪽 요약
- `debrief speak` 명령, 메뉴바 앱, Stop 훅에서 문장을 뽑는 방식

## 요구 사항

- Apple Silicon, macOS 14 이상
- Codex, Claude Code, Grok 중 하나 이상
- 소스 설치에는 Rust 툴체인(`rustup`)

버전은 `0.8.4`입니다. 설치는 Homebrew 포뮬러 `sparktype/tap/debrief`입니다.

## 설치

```sh
brew install sparktype/tap/debrief
debrief install
```

Homebrew 설치는 실행 파일을 복사하지 않고 LaunchAgent·MCP·훅이 `/opt/homebrew/bin/debrief`를 가리킵니다. 버전이 들어간 Cellar 경로는 `brew cleanup`에 지워지므로 쓰지 않습니다. 업그레이드는 다음과 같습니다.

```sh
brew upgrade sparktype/tap/debrief
debrief restart          # 떠 있는 데몬을 새 바이너리로 바꿉니다
debrief install --repair # 스킬·훅이 바뀐 릴리스만(CHANGELOG 안내)
```

0.8.3 이하에서 올라오면 `debrief install --repair`를 한 번 실행합니다. 이전 `~/.local/bin/debrief` 복사본(설치 기록과 같을 때만)을 지우고, 훅·MCP·LaunchAgent 경로를 바꾸고, 설정과 모델을 `~/.debrief`로 옮깁니다. Codex 훅 명령이 바뀌므로 `/hooks`에서 한 번 다시 신뢰합니다.

소스에서 빌드할 때는 Rust 툴체인이 필요합니다.

```sh
git clone https://github.com/sparktype/debrief.git
cd debrief
cargo build --release
env -u HF_HUB_OFFLINE ./target/release/debrief install
```

소스 빌드는 실행 파일을 `~/.local/bin/debrief`로 복사합니다. 셸에서 `debrief`를 찾으려면 `~/.local/bin`이 `PATH`에 있어야 합니다. LaunchAgent는 절대 경로로 데몬을 띄우므로, 경로가 없어도 재생 자체는 됩니다.

```sh
export PATH="$HOME/.local/bin:$PATH"
debrief status
```

`HF_HUB_OFFLINE`이 켜져 있으면 모델 다운로드 전에 해제합니다. huggingface.co에 닿지 않는 망이면 `HF_ENDPOINT=https://<미러> debrief install`로 미러에서 받습니다(sha256 검증은 그대로). 원본 저장소(`Supertone/supertonic-3`)에서 받지 못하면 같은 파일을 담은 공개 미러(`codeguru76/supertonic-3`)로 한 번 더 시도합니다. 어느 쪽이든 sha256이 맞지 않으면 설치하지 않습니다. 이미 검증된 모델이 있으면 `debrief install --repair`로 다시 받지 않습니다. 설치가 끝나면 `debrief doctor`로 확인합니다.

`debrief install`은 다음 순서로 진행합니다.

1. 이전 위치(`~/Library/Application Support/debrief/`)의 `config.json`·`models/`가 있고 `~/.debrief`에 없으면 옮깁니다.
2. 소스 빌드는 실행 파일을 `~/.local/bin/debrief`에 복사합니다 (원자적 교체, 모드 `0755`). 그 경로가 디렉터리면 설치를 멈추고 지우지 않습니다. Homebrew 설치는 복사하지 않고 `/opt/homebrew/bin/debrief`를 씁니다.
3. Supertonic 3을 `~/.debrief/models/`에 두고 체크섬을 확인합니다.
4. 선택한 호스트에 MCP, 스킬, 훅을 절대 경로로 넣습니다. 실행 파일 경로가 바뀌면 이전에 설치한 훅 항목을 새 항목으로 바꾸고, MCP 항목은 호스트가 덧붙인 필드(Claude의 `type`·`env`)를 남긴 채 `command`만 고칩니다. Grok 훅은 `~/.grok/hooks/debrief.json` 한 파일이고, 턴마다 읽을 브리핑 문단은 넣지 않습니다.
5. `~/Library/LaunchAgents/com.debrief.tts.plist`를 쓰고 `debrief daemon`을 부트스트랩합니다.

호스트를 제한하려면 `--codex`, `--claude`, `--grok`를 조합합니다. 플래그가 없으면 세 호스트 모두입니다. `--repair`는 소유한 파일을 다시 맞추고, 사용자가 고친 파일은 다이제스트가 다르면 덮어쓰지 않습니다.

Codex만 사용하면 `debrief install --codex --repair`를 실행합니다. 별도 프로필은 `CODEX_HOME=/절대/경로 debrief install --codex --repair`로 선택하며, `doctor`와 `uninstall`에도 같은 환경변수를 전달합니다. 훅과 MCP는 해당 폴더의 `hooks.json`, `config.toml`에 두고, 스킬은 공용 `~/.agents/skills`에 둡니다. 기본값은 `~/.codex`이며 다른 프로필의 설정을 자동으로 옮기거나 삭제하지 않습니다. 설치 명세는 사용자당 Codex 프로필 하나를 관리하므로, 프로필을 옮길 때는 이전 `CODEX_HOME`으로 `uninstall --codex`한 다음 새 값으로 설치합니다.

`plugins/debrief`는 스킬 진입점입니다. MCP·생명주기 훅 등록은 `debrief install`이 맡습니다. 예전 플러그인을 함께 사용했다면 갱신하거나 비활성화해 그 플러그인의 시작 훅이 설치기 훅과 중복 실행되지 않게 합니다. Codex의 `/hooks`(App: Review hooks) 검토·승인은 사용자가 수행합니다.

| 호스트 | 설치 후 |
| --- | --- |
| Claude Code | `~/.claude.json`의 `mcpServers["debrief"]`. 스킬은 `~/.claude/skills`. Claude를 재시작하면 `mcp__debrief__speak`, `mcp__debrief__install`이 보입니다. |
| Codex | MCP는 `$CODEX_HOME/config.toml`, 훅은 `$CODEX_HOME/hooks.json` (미지정 시 `~/.codex`). 지금 파일의 해시가 신뢰 기록과 다르거나 없으면 설치와 `debrief doctor`가 `/hooks` 검토를 안내합니다. 이미 맞으면 그 문장은 나오지 않습니다. 스킬은 `~/.agents/skills`. |
| Grok | MCP는 `~/.grok/config.toml`의 `[mcp_servers.debrief]`. 부작용 훅은 `~/.grok/hooks/debrief.json`입니다. 지난 브리핑을 끊고 고정 알림만 말하며, 턴 브리핑 문단은 넣지 않습니다. 집 밖 폴더는 `/hooks-trust`가 필요합니다. `/mcps`로 `debrief__speak`, `debrief__install`을 갱신합니다. 스킬은 `~/.grok/skills`. |

로그인하면 LaunchAgent가 `debrief daemon`을 띄웁니다. 오디오는 GUI 세션에서 재생됩니다.

## 명령

인자 없이 실행하면 한국어 사용법(서비스·음성 설정·재생·설치·에이전트 연동 묶음)이 표준 출력으로 나오고 종료 코드는 0입니다. 알 수 없는 명령은 표준 에러와 종료 코드 64입니다.

```sh
debrief help
debrief status [--line]
debrief doctor
debrief mute [on|off|toggle]
debrief mode [normal|focus|quiet|verbose|night]
debrief companion [on|off|toggle]
debrief skip [--all]
debrief replay [n]
debrief allow [id]
debrief deny [id]
debrief start
debrief stop
debrief restart
debrief uninstall [--codex] [--claude] [--grok] [--gemini]
```

`debrief status`는 데몬이 내려가 있어도 종료 코드 0입니다.

```text
debrief 0.8.4

서비스
  프로세스      실행 중
  소켓          있음
  LaunchAgent   설치됨
  모델          <revision>
  첫 소리 지연  p50 1.2초 · p95 3.4초 (최근 37건)

설정
  음소거           꺼짐
  모드             normal
  도우미 음성      켜짐
  효과음           켜짐
  방해금지 연동    꺼짐
  마이크 연동      꺼짐
  영어 듣기        꺼짐
  세션 레이블      켜짐
  팀 알림          꺼짐
  긴 턴 완료 알림  60초
  브리핑 리마인더  꺼짐
```

항목 이름과 값은 열을 맞춰 정렬합니다. 서비스 묶음의 `소켓`은 연결이 되면 `있음`, 파일만 남고 연결되지 않으면 `응답 없음`입니다. `첫 소리 지연`은 발화를 받은 때부터 첫 문장이 들리기까지의 시간이며(효과음 포함), `~/Library/Caches/debrief/latency.jsonl`에 발화마다 한 줄씩 남습니다.

`debrief status --line`은 상태 표시줄용 한 줄입니다. `debrief 꺼짐`(데몬 소켓 응답 없음), `debrief 음소거`, `debrief normal`, `debrief quiet · 도우미 꺼짐`처럼 지금 가장 중요한 상태 하나를 보여 줍니다. Claude Code `statusLine`이나 claude-hud, Grok Build 상태 표시줄에 넣어 씁니다.

모델을 쓸 수 없으면 `revision (사용할 수 없음)`입니다. 방해금지·마이크 연동으로 모드가 올라가 있으면 `모드  normal (지금 quiet입니다. 다른 앱이 마이크를 사용 중입니다.)`처럼 저장된 모드와 이유가 함께 붙습니다. 방해금지뿐이면 `방해금지가 켜져 있습니다.`, 둘 다면 `다른 앱이 마이크를 사용 중이고 방해금지가 켜져 있습니다.`입니다. night은 올리지 않습니다.

| 명령 | 동작 |
| --- | --- |
| `debrief mute` | 인자가 없으면 토글합니다. `on` / `off`는 지정입니다. 다음 발화부터 적용됩니다. |
| `debrief mode` | 인자가 없으면 `현재 모드는 <mode>입니다.` 값이 있으면 `모드를 <mode>로 설정했습니다.` |
| `debrief companion` | 도우미 음성(companion lane)을 켜거나 끕니다. 꺼도 work lane은 음소거가 아니면 재생됩니다. |
| `debrief skip` | 지금 재생 중인 발화만 끊고 다음 발화는 이어서 재생합니다. `--all`이면 대기열도 비웁니다. Claude·Codex·Grok에서 새 프롬프트를 보내면 그 세션의 지난 도우미 브리핑은 자동으로 끊깁니다(결정 대기·알림·다른 세션 발화는 그대로). Grok에서 사용자가 턴을 끊으면(`StopCancelled`의 `user_interrupt`) 그 세션 브리핑도 끊습니다. |
| `debrief replay` | 최근 재생한 발화 n개(1–10, 기본 1)를 오래된 순서로 다시 들려줍니다. 기록은 데몬 메모리에만 있어 재시작하면 비워집니다. |
| `debrief allow` / `debrief deny` | `permissionRelay`로 중계된 Claude Code 권한 요청에 답합니다. id 없이 실행하면 대기 요청이 하나일 때 도구·설명·입력 미리보기를 보여 주고 한 번 더 묻습니다. 여럿이면 id 목록을 보여 줍니다. 10분 넘은 요청은 버립니다. |
| `debrief session` | 세션별 음소거입니다. `off`를 실행한 뒤 5분 안에 프롬프트를 보낸 세션이 음소거되고(그 세션의 speak·훅 알림·결정 대기 모두), `on`은 같은 방식으로 해제합니다. Claude·Codex는 “이 세션을 음소거했습니다.”를 보여 줍니다. `list`는 음소거된 세션과 대기 요청, `clear`는 모두 비웁니다. Claude Code 안에서는 `! debrief session off`. `session` 없이 보낸 speak는 막지 않습니다 |
| `debrief doctor` | 진단입니다. 정상이 아닌 항목이 있으면 종료 코드 1입니다. 소켓 파일이 있어도 연결되지 않으면 `socket.unreachable`(복구 `debrief restart`)입니다. |
| `debrief start` | 있는 plist만 부트스트랩합니다. plist가 없으면 `debrief install`을 안내하고 종료 코드 1입니다. 이미 실행 중이면 프로세스를 바꾸지 않습니다. |
| `debrief stop` | 에이전트를 끄고 bootout 합니다. 실행 파일과 plist는 남습니다. |
| `debrief restart` | 실행 중이어도 에이전트를 내렸다가 다시 올립니다. 실행 파일·plist·설정은 바꾸지 않고, 데몬 메모리의 다시 듣기 기록은 사라집니다. brew로 업그레이드한 새 바이너리는 `debrief install`이 복사합니다. |
| `debrief uninstall` | 배선을 제거하고, 다이제스트가 설치 기록과 같은 실행 파일만 지웁니다. |

### 모드

| 모드 | 효과 |
| --- | --- |
| `normal` | 기본. main과 subagent를 재생합니다. 볼륨 상한 1.0 |
| `focus` | `priority=subagent`를 재생하지 않습니다 |
| `quiet` | 볼륨 상한 0.45. subagent를 재생하지 않습니다 |
| `verbose` | subagent를 포함합니다. 볼륨 상한 1.0 |
| `night` | 볼륨 상한 0.20. subagent를 재생하지 않습니다 |

### 진단이 안내하는 복구

처음 맞는 한 줄만 따릅니다.

| 상태 | 복구 |
| --- | --- |
| plist가 없거나 모델이 없거나 손상됨 | `debrief install --repair` |
| 프로세스는 있는데 소켓이 없음 | `debrief install --repair` |
| plist는 있는데 프로세스가 없음 | `debrief start` |

모델이 없으면 데몬은 `last-error.json`만 남기고 소켓을 열지 않은 채 대기합니다. 이때 `debrief start`는 이미 실행 중이라 프로세스를 바꾸지 않습니다. 모델을 둔 뒤 `debrief install --repair`로 교체합니다.

전송이나 합성 실패는 `~/Library/Caches/debrief/last-error.json`에 기록되고 `debrief doctor`에 나옵니다. 에이전트 턴은 막지 않습니다. 설치·시작·중지에 실패하면 화면에는 경어와 안정된 코드(`app/command_failed`, `daemon/start_failed`, `daemon/stop_failed`, `daemon/run_failed`)만 나오고, 자세한 원인은 같은 파일에 남습니다.

Codex 훅은 지금 `hooks.json` 인덱스(빈 그룹을 포함한 배열 위치)의 해시가 `[hooks.state]`와 같을 때만 신뢰된 것으로 봅니다. 없거나 다르면 `hooks.codex.untrusted`와 함께 “Codex에서 /hooks를 열어 debrief hook을 검토하고 신뢰하세요.”가 나옵니다. 예전 인덱스에만 같은 해시가 있어도 미신뢰입니다. `enabled = false`는 `hooks.codex.disabled`, `[features] hooks = false`는 `hooks.codex.feature_disabled`이고, 둘 다 미신뢰로 부르지 않습니다. config.toml을 읽지 못하면 `hooks.codex.config_unreadable`이며 신뢰했다고 말하지 않습니다. Grok 훅 파일이 있고 지금 폴더가 집 밖이며 `~/.grok/trusted_folders.toml`에 없으면 `hooks.grok.folder_untrusted`와 `/hooks-trust` 안내가 나옵니다. 집과 파일 시스템 루트는 신뢰된 것으로 봅니다.

## 설정

설정은 `~/.debrief/config.json` 한 파일입니다(폴더 권한 `0700`). 데몬은 발화마다 이 파일을 다시 읽으므로 재시작이 필요 없습니다. 바꾸는 방법은 CLI입니다. 잘못된 값은 파일을 쓰기 전에 거절되고, 저장에 실패하면 `설정을 저장하지 못했습니다.`이며 파일은 그대로입니다. JSON이 깨져 읽히지 않으면 그 발화는 기본값(모드 `normal`, 음소거 꺼짐, 도우미 음성 켜짐)으로 재생됩니다.

```sh
debrief mute on
debrief mode night
debrief companion off
debrief status
```

처음 저장되면 이런 모양입니다. 키 순서는 저장 시 정렬됩니다.

```json
{
  "categoryVoices": {},
  "companionEnabled": true,
  "mode": "normal",
  "muted": false,
  "voiceSpeeds": {},
  "volumeCeilings": {
    "focus": 1,
    "night": 0.2,
    "normal": 1,
    "quiet": 0.45,
    "verbose": 1
  }
}
```

| 키 | 의미 | 바꾸는 명령 |
| --- | --- | --- |
| `muted` | 켜면 모든 발화를 재생하지 않습니다 | `debrief mute` |
| `mode` | `normal` `focus` `quiet` `verbose` `night` | `debrief mode` |
| `companionEnabled` | 끄면 companion lane만 빠집니다 | `debrief companion` |
| `volumeCeilings` | 모드별 볼륨 상한. 위 표의 기본값 | CLI는 이 맵을 바꾸지 않습니다 |
| `categoryVoices` | 역할 이름 → 목소리(`F1`–`M5`). 훅이 서브에이전트·작업 레인에 안내하는 역할 목소리를 덮어씁니다. 비어 있거나 알 수 없는 역할·목소리는 아래 역할 기본값 | 설정 파일을 직접 고칩니다 |
| `voiceSpeeds` | 역할별 속도. 비어 있으면 요청의 `speed` | 설치가 비워 둡니다 |
| `earcons` | 결정 대기·주의·실패·완료 알림 앞의 짧은 효과음. 기본 켜짐, 음소거면 나지 않습니다. 45초를 넘긴 도우미 발화를 버릴 때도 완료음을 한 번 냅니다. 결정 대기·다시 듣기·작업 레인은 내지 않습니다 | 설정 파일에서 `"earcons": false` |
| `micSync` | 다른 앱이 마이크를 쓰는 동안(통화·회의) 유효 모드를 최소 quiet로 올립니다. 녹음하지 않고 사용 여부만 읽습니다(macOS 14.2+). 기본 꺼짐 | `debrief mic on` |
| `english` · `englishSpeed` | 영어 듣기 모드. 브리핑·고정 알림을 영어로 내고 모든 발화를 `englishSpeed`(0.7–2.0, 기본 0.9)로 재생합니다. 기본 꺼짐 | `debrief english on` · `debrief english speed 0.8` |
| `synthesisSteps` | Supertonic 디노이징 단계 수(2–16, 기본 8). 낮추면 첫 소리가 빨라지지만 4에서는 이상한 소리가 섞였습니다(같은 47자 문장에서 4는 0.43초, 5는 0.52초, 8은 0.78초). 범위 밖 값은 8 | 설정 파일에서 `"synthesisSteps": 5` |
| `prosodyPunctuation` | relieved·warm 감정일 때 문장 끝 `.`을 `!!`, `?`를 `?!`로 바꿔 억양을 살립니다. 기본 켜짐(2026-11-25 청취) | 설정 파일에서 `"prosodyPunctuation": false` |
| `companionVoice` | 도우미 목소리를 하나로 고정합니다(`F1`–`M5`). 고정하면 세션마다 돌지 않고 훅 알림도 같은 목소리입니다. 비어 있거나 모르는 이름이면 지금처럼 세션마다 순환합니다 | 설정 파일에서 `"companionVoice": "M4"` |
| `nightWhisper` | night 모드에서 문장마다 Supertonic `<whisper>` 표현 태그를 붙입니다. 2026-11-25 청취 뒤 기본 꺼짐 유지 | 설정 파일에서 `"nightWhisper": true` |
| `briefingReminder` | 에이전트가 말없이 `longTurnSeconds` 넘게 걸린 턴을 끝내려 하면 Stop 훅이 한 번 되돌려 `speak` 브리핑을 요청합니다(Claude와 Grok은 `additionalContext`, Codex는 `decision: block`). 되돌린 뒤에도 말하지 않으면 기존 완료 알림이 나옵니다. quiet·night·음소거에서는 되돌리지 않습니다. 모델 호출이 한 번 늘어서 기본 꺼짐 | 설정 파일에서 `"briefingReminder": true` |
| `permissionRelay` | Claude Code 채널 권한 중계. 켜고 `claude --dangerously-load-development-channels server:debrief`로 실행하면 도구 승인 요청이 debrief로 중계되고 `debrief allow`·`debrief deny`로 답할 수 있습니다(터미널 대화상자도 그대로 열려 있고 먼저 온 답이 쓰입니다). Channels는 research preview이고, Team·Enterprise는 관리자가 `channelsEnabled`를 켜야 합니다. 기본 꺼짐 | 설정 파일에서 `"permissionRelay": true` |
| `pronunciations` | 단어 → 읽을 표기. 합성 직전에 단어 단위로 대소문자를 무시하고 바꿉니다. 사용자 항목이 없으면 debrief·Codex·Grok·MCP를 디브리프·코덱스·그록·엠씨피로 읽습니다. 같은 단어를 적으면 그 표기가 이기고, 단어 그대로 적으면 기본 읽기를 끕니다. 파일의 기본 항목은 설치가 넣지 않습니다. 다시 듣기 기록은 원문을 유지합니다 | 설정 파일을 직접 고칩니다 |

호스트 배선은 설정 파일과 별개입니다. `debrief install`이 절대 경로로 넣고, `debrief install --repair`가 소유한 파일만 다시 맞춥니다. 직접 고친 파일은 다이제스트가 다르면 남습니다.

| 호스트 | 파일 | 설치 후 |
| --- | --- | --- |
| Claude Code | `~/.claude.json` | `mcpServers.debrief`. Claude를 재시작 |
| Claude Code | `~/.claude/settings.json` | 시작 훅 |
| Claude Code | `~/.claude/skills/debrief-install` `debrief-speak` | 스킬 |
| Codex | `~/.codex/config.toml` | MCP 서버 `debrief` |
| Codex | `~/.codex/hooks.json` | 시작 훅 + PermissionRequest(말하지 않음)·Stop·SessionEnd·PreCompact·PostCompact·Interrupt. 해시가 없을 때만 `/hooks`에서 신뢰 |
| Codex | `~/.agents/skills/` | 같은 세 스킬 |
| Grok | `~/.grok/config.toml` | `[mcp_servers.debrief]`. `/mcps` |
| Grok | `~/.grok/hooks/debrief.json` | SessionStart·UserPromptSubmit·Stop·StopFailure·Notification·PermissionDenied·PreCompact·PostCompact·StopCancelled·SessionEnd. 브리핑 문단은 넣지 않습니다. 집 밖은 `/hooks-trust` |
| Grok | `~/.grok/skills/` | 같은 세 스킬 |
| Gemini CLI (옵트인 `--gemini`) | `~/.gemini/settings.json` | `mcpServers.debrief`(도구 이름 `mcp_debrief_speak`) + 훅 SessionStart·BeforeAgent·AfterAgent·Notification(권한)·SessionEnd·PreCompress. 스킬은 Gemini가 읽는 `~/.agents/skills/`를 공유합니다. 매 호출 확인이 번거로우면 Gemini에서 이 도구를 항상 허용으로 고르세요 |

Grok 조각은 이 형태입니다. `command`는 설치된 실행 파일의 절대 경로입니다.

```toml
# BEGIN debrief-mcp
[mcp_servers.debrief]
command = "/opt/homebrew/bin/debrief"
args = ["mcp"]
enabled = true
startup_timeout_sec = 15
tool_timeout_sec = 120
# END debrief-mcp
```

한 호스트만 다시 맞출 때는 `debrief install --claude --repair`처럼 플래그를 줍니다. MCP가 이미 되면 `install` 도구에 `{ "hosts": ["claude"], "repair": true }`를 넘깁니다.

## 에이전트가 말하는 방법

사용자에게 보이는 턴이 끝날 때 `speak`를 한 번 호출합니다. 두 문장, 사용자 언어: 무엇이 바뀌었는지, 다음에 할 행동 하나. 코드를 작성·수정·분석한 턴에서는 인지 부채를 줄이고 코드 오너십을 지키도록, 다음 행동이 사용자가 직접 확인해야 할 핵심(동작 변경, 삭제, 보안·데이터 경로, 에이전트의 가정, 확인·되돌리기 방법)이 됩니다. 새 사실도 다음 행동도 없으면 도구를 생략합니다. 채팅 본문에 발화 JSON이나 HTML 주석을 넣지 않습니다.

| 필드 | 필수 | 설명 |
| --- | --- | --- |
| `text` | 예 | 800자 이하 |
| `voice` | 예 | `F1`–`F5`, `M1`–`M5`. 도우미는 세션마다 이 목록을 돌고, 작업 레인은 역할표를 씁니다 |
| `speed` | 예 | 0.7–2.0. 도우미는 약 0.93 |
| `volume` | 예 | 0.0–1.0. 도우미는 약 0.85 |
| `priority` | 아니오 | `main` (기본) 또는 `subagent` |
| `lane` | 아니오 | `companion` (기본, 관찰) 또는 `work` (사실) |
| `emotion` | 아니오 | `neutral` `warm` `focused` `concerned` `relieved` `tired`. 재생 성향만 바꿉니다 |
| `session` | 아니오 | 호스트 세션 아이디. 같으면 도우미 목소리가 유지됩니다. 없으면 이 MCP 프로세스가 받은 목소리를 씁니다 |
| `intent` | 아니오 | `decision`만 허용. 사용자가 결정·승인해야 작업이 이어질 때. 효과음과 함께 quiet·night·도우미 꺼짐에서도 들리고, 음소거만 막습니다. main에서만 적용됩니다 |

데몬 소켓이 응답하지 않으면 Claude·Codex의 SessionStart·UserPromptSubmit과 Grok의 SessionStart가 화면에 `debrief restart` 안내(`systemMessage`)를 세션당 10분에 한 번 띄웁니다. Grok은 그 안내를 UserPromptSubmit·StopFailure·압축·SessionEnd에 남기지 않습니다. 음소거 중이거나 데몬에 전하지 못한 훅 알림(권한 요청·입력 대기·실패 등)은 Claude Code가 터미널 데스크톱 알림(`terminalSequence`, Ghostty·Warp는 OSC 777, 그 밖은 OSC 9)으로 대신 띄웁니다.

성공 응답은 `{"ok":true,"mode":"<유효 모드>"}`이고 음소거면 `"muted":true`가 붙습니다. 마이크나 방해금지 때문에 모드가 올라갔을 때만 `"reason"`이 붙습니다. Claude·Codex 시작 계열 context에는 모드 지침(focus 한 문장, quiet 짧게 또는 침묵, night 결정 대기만, 음소거면 호출 생략)이 붙고, quiet가 올라간 이유에 따라 `(mic)`, `(dnd)`, `(dnd, mic)`가 붙습니다. Grok 훅은 이 문단을 넣지 않습니다. 같은 계약은 스킬과 `speak` 응답이 맡습니다.

설치가 성공하면 “설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.”를 한 번 말합니다(작업 레인, 완료음). 데몬이나 스피커가 없어도 설치는 성공이고, `debrief doctor`에 `install/chime_unavailable`이 남습니다. `debrief speak` 명령은 없습니다.

서브에이전트는 사용자를 브리핑하지 않지만, 작업이 끝나면 `priority=subagent`, `lane=work`, 사실 한 줄을 한 번 말합니다.

도구 이름:

| 도구 | Claude Code | Grok |
| --- | --- | --- |
| `speak` | `mcp__debrief__speak` | `debrief__speak` |
| `install` | `mcp__debrief__install` | `debrief__install` |

Codex 도구 이름은 서버 `debrief`의 `speak`와 `install`입니다. Grok은 필요하면 `search_tool` 다음 `use_tool`입니다.

`install` 인자 `hosts`는 `codex`, `claude`, `grok` 배열이고 생략하면 전체입니다. `repair` 기본값은 `true`입니다. 첫 모델 다운로드는 MCP 시간 제한을 넘길 수 있으니 그때는 셸 `debrief install`을 씁니다.

역할별 기본 목소리는 reviewer `M2`, planner `M1`, builder `M4`, tester `F2`, explorer `F3`, optimizer `M3`, guardian `M5`, ops `F4`, specialist `F5`, 그 외 `F1`입니다. 역할마다 목소리가 다릅니다.

도우미 목소리는 세션마다 `F1`부터 `M5`까지 돌아갑니다. 같은 세션 아이디는 같은 목소리를 유지하고, 열 개를 넘기면 처음부터 다시 씁니다. `speak`의 `session`에 호스트 세션 아이디를 넘기면 그 목소리로 재생합니다. 아이디가 없으면 그 MCP 프로세스가 받은 목소리로 재생합니다. 작업 레인은 역할표를 그대로 씁니다.

## 디스크

```text
/opt/homebrew/bin/debrief            (Homebrew. 소스 빌드는 ~/.local/bin/debrief)
~/.debrief/config.json
~/.debrief/models/
~/Library/Application Support/debrief/install-manifest.json
~/Library/Application Support/debrief/session-voices.json
~/Library/Application Support/debrief/debrief.sock
~/Library/Caches/debrief/daemon.pid
~/Library/Caches/debrief/last-error.json
~/Library/LaunchAgents/com.debrief.tts.plist
```

## 문서

| 문서 | 내용 |
| --- | --- |
| [ONBOARDING.md](ONBOARDING.md) | 첫 설치와 매일 쓰는 명령 |
| [DEVELOPER.md](DEVELOPER.md) | 빌드, 구조, 변경 규칙 |
| [docs/superpowers/specs/2026-09-29-daemon-single-binary-design.md](docs/superpowers/specs/2026-09-29-daemon-single-binary-design.md) | 데몬과 CLI 계약. 본문 식별자는 초안의 chorus |
| [docs/superpowers/specs/2026-07-19-mcp-speak-tool-design.md](docs/superpowers/specs/2026-07-19-mcp-speak-tool-design.md) | MCP speak / install |
| [docs/superpowers/specs/2026-07-22-reflective-companion-design.md](docs/superpowers/specs/2026-07-22-reflective-companion-design.md) | lane, emotion, 도우미 음성 |
| [docs/superpowers/specs/2026-09-30-rust-rewrite-design.md](docs/superpowers/specs/2026-09-30-rust-rewrite-design.md) | Rust 재작성: 크레이트 경계, 배포 파이프라인 |
| [docs/archive/](docs/archive/) | Python 시대 기록. 현재 제품 설명이 아님 |
