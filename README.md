# vox

![vox. 에이전트가 고른 문장을 이 Mac에서 읽습니다. Codex, Claude Code, Grok이 speak로 넘기면 로컬 데몬이 Qwen3-TTS 1.7B CustomVoice로 재생합니다.](docs/images/banner.png)

Apple Silicon Mac에서 Codex, Claude Code, Grok이 고른 문장을 로컬에서 읽어 주는 TTS입니다. Rust 바이너리가 `LaunchAgent`로 상주하고, `vox init`이 준비하는 MLX 추론 워커가 **Qwen3-TTS 1.7B CustomVoice** 하나로 한국어와 영어 듣기 모드를 모두 읽습니다. 에이전트는 MCP `speak`로 말합니다.

## 하는 일

호스트가 `/opt/homebrew/bin/vox mcp`(소스 빌드는 `~/.local/bin/vox mcp`)를 짧게 띄웁니다. `speak`는 문장과 감정·어조·속도 파라미터를 검사한 뒤 Unix 소켓으로 넘기고, 상주 프로세스 `vox daemon`이 추론 워커에 문장 단위로 요청해 현재 GUI 세션에서 재생합니다. Qwen은 24 kHz 모노를 스트리밍합니다. 같은 머신·96자 첫 문장·각 1~2회 실측(Candle F16 대 mlx-audio 8bit, speed 차이 있음)에서 첫 소리가 Candle 9.5~25초에서 약 0.75초로 줄어 이 구조를 택했습니다. Claude와 Codex는 시작 훅으로 말하기 규약을 받고, Grok은 스킬과 MCP 도구 설명이 그 규약입니다.

포함되는 것:

- 헤드리스 데몬과 CLI (`init`, `status`, `doctor`, `mute`, `session`, `mode`, `companion`, `dnd`, `mic`, `english`, `skip`, `replay`, `allow`, `deny`, `start`, `stop`, `restart`)
- MCP `speak`, `install`
- Claude / Codex 훅 (SessionStart, UserPromptSubmit, SubagentStart 컨텍스트 + Stop 고정 문구 알림 + SessionEnd 정리. PermissionRequest 알림은 Claude만 냅니다. Codex는 자동 심사 전에 이 훅이 돌아 실제 승인 대기를 알 수 없으므로 말하지 않습니다. Claude에는 StopFailure, Notification, Elicitation, PermissionDenied, TeammateIdle, TaskCompleted 알림 추가)과 세 호스트용 스킬 (옵트인 Gemini CLI 포함)

범위 밖:

- 음성 인식, 마이크 녹음(사용 중 여부만 마이크 연동이 읽음), vox 쪽 요약
- `vox speak` 명령, 메뉴바 앱, Stop 훅에서 문장을 뽑는 방식

## 요구 사항

- Apple Silicon, macOS 14 이상 (Metal GPU 가속)
- Codex, Claude Code, Grok 중 하나 이상
- `uv`(Homebrew 설치는 자동, 첫 `vox init`에 패키지·모델 다운로드와 약 5GB 여유 공간)
- 소스 설치에는 Rust 툴체인(`rustup`)

이 체크아웃의 버전은 `0.13.0`입니다.

## 설치

### Homebrew 설치

```sh
brew install sparktype/tap/vox
vox init      # 음성 런타임과 모델 (첫 실행은 수 분, 수 GB)
vox install   # 호스트 배선
```

Homebrew 설치는 실행 파일을 복사하지 않고 LaunchAgent·MCP·훅이 `/opt/homebrew/bin/vox`를 가리킵니다. 버전이 들어간 Cellar 경로는 `brew cleanup`에 지워지므로 쓰지 않습니다. 업그레이드는 다음과 같습니다.

```sh
brew upgrade sparktype/tap/vox
vox restart          # 떠 있는 데몬을 새 바이너리로 바꿉니다
vox doctor           # runtime.lock이 어긋나면 vox init --repair를 안내합니다
vox install          # 스킬·훅이 바뀐 릴리스만(CHANGELOG 안내). 설치는 항상 멱등 수리라 --repair는 호환용입니다
```

### 기존 설치에서 vox로 옮기기

1. 기존 `debrief` 실행 파일로 `debrief uninstall`을 실행해 등록을 해제합니다. 별도 Codex 프로필을 썼다면 설치 때와 같은 `CODEX_HOME`을 지정합니다. 호스트 설정에 직접 추가했거나 수정한 `debrief` MCP·훅이 남으면 해당 항목만 확인해 제거하고, 예전 플러그인도 비활성화합니다.
2. 예전 설정을 이어 쓰려면 `~/.debrief/config.json`을 `~/.vox/config.json`으로 복사합니다. 대상 파일이 이미 있으면 기존 내용과 비교해 필요한 설정만 옮깁니다. 이전 모델은 원래 위치에 두고 `vox init`이 새 Qwen 모델을 받게 합니다.
3. 아래 소스 빌드 또는 위 Homebrew 절차로 `vox`를 설치하고 `vox init`을 실행합니다. 전에 쓰던 호스트만 등록하려면 같은 호스트 플래그를 지정합니다. 호스트를 다시 열고 Codex에서는 `/hooks`에서 Vox 훅을 검토합니다.

### 소스에서 설치

Rust 툴체인을 준비한 뒤 이 저장소의 체크아웃에서 실행합니다.

```sh
cargo build --release --locked
./target/release/vox init
./target/release/vox install
```

소스 빌드는 실행 파일을 `~/.local/bin/vox`로 복사합니다. 셸에서 `vox`를 찾으려면 `~/.local/bin`이 `PATH`에 있어야 합니다. LaunchAgent는 절대 경로로 데몬을 띄우므로, 경로가 없어도 재생 자체는 됩니다.

```sh
export PATH="$HOME/.local/bin:$PATH"
vox status
```

### 음성 런타임 준비 (`vox init`)

Homebrew 포뮬러는 바이너리만 설치하고 `uv`에 의존합니다(`depends_on "uv"`, 소스 빌드면 `brew install uv`). 첫 `vox init`에는 디스크 여유 공간 약 5GB가 필요합니다. PyPI 패키지와 Hugging Face 모델을 내려받으므로 첫 실행은 수 분이 걸릴 수 있습니다. 사내 네트워크에서는 프록시를 설정하거나 `HF_ENDPOINT=https://<미러> vox init`으로 Hugging Face 미러를 지정합니다.

1. `uv`를 확인합니다(없으면 `runtime/uv_missing`, `brew install uv` 안내).
2. 디스크 여유를 확인합니다(`runtime/disk_space`).
3. Python 3.12 venv를 `~/.vox/runtime/venv/`에 만들고 해시 고정 `requirements.lock`대로 설치합니다(`runtime/install_failed`).
4. 워커(`worker.py`)·잠금·`runtime.json`을 `~/.vox/runtime/`에 기록합니다.
5. 모델(기본 `mlx-community/Qwen3-TTS-12Hz-1.7B-CustomVoice-8bit`, 리비전 `41d3337e…` 고정)을 `~/.vox/models/qwen3-tts-mlx/`에 이어받기로 받습니다(`runtime/model_download_failed`).
6. 워커를 띄워 `ready`를 기다리는 핸드셰이크를 합니다(`runtime/handshake_failed`).

멱등이라 이미 준비돼 있으면 “이미 준비되어 있습니다.”만 내고, 어긋난 부분이 있으면 그 부분만 고칩니다. 매번 워커를 띄워 확인하며, `vox init --repair`는 그 확인이 실패하면 venv를 다시 만들고 모델을 강제로 다시 받습니다. `brew upgrade`로 내장 잠금이 바뀌면 `vox doctor`가 `vox init --repair`를 안내합니다. 런타임이 없으면 데몬은 `runtime/not_initialized`로 대기하고 훅이 “먼저 `vox init`을 실행해 주세요.”를 보여 줍니다. 워커 로그는 `~/Library/Caches/vox/worker.log`입니다. 8bit 양자화의 음질은 청취 검토 전이라 bf16으로 바뀔 수 있습니다.

설치가 끝나면 `vox doctor`로 확인합니다.

`vox install`은 다음 순서로 진행합니다.

1. `~/.vox` 디렉터리와 설정 경로를 준비합니다.
2. 소스 빌드는 실행 파일을 `~/.local/bin/vox`에 복사합니다 (원자적 교체, 모드 `0755`). 그 경로가 디렉터리면 설치를 멈추고 지우지 않습니다. Homebrew 설치는 복사하지 않고 `/opt/homebrew/bin/vox`를 씁니다.
3. (모델은 받지 않습니다. 위 `vox init`이 맡습니다.)
4. 선택한 호스트에 MCP, 스킬, 훅을 절대 경로로 넣습니다. 실행 파일 경로가 바뀌면 이전에 설치한 훅 항목을 새 항목으로 바꾸고, MCP 항목은 호스트가 덧붙인 필드(Claude의 `type`·`env`)를 남긴 채 `command`만 고칩니다. Grok 훅은 `~/.grok/hooks/vox.json` 한 파일이고, 턴마다 읽을 브리핑 문단은 넣지 않습니다.
5. `~/Library/LaunchAgents/com.vox.tts.plist`를 쓰고 `vox daemon`을 부트스트랩합니다.

호스트를 제한하려면 `--codex`, `--claude`, `--grok`, `--gemini`를 조합합니다. 플래그가 없으면 기본 세 호스트(Claude, Codex, Grok) 모두입니다. `--repair`는 소유한 파일을 다시 맞추고, 사용자가 고친 파일은 다이제스트가 다르면 덮어쓰지 않습니다.

Codex만 사용하면 `vox install --codex --repair`를 실행합니다. 별도 프로필은 `CODEX_HOME=/절대/경로 vox install --codex --repair`로 선택하며, `doctor`와 `uninstall`에도 같은 환경변수를 전달합니다. 훅과 MCP는 해당 폴더의 `hooks.json`, `config.toml`에 두고, 스킬은 공용 `~/.agents/skills`에 둡니다. 기본값은 `~/.codex`이며 다른 프로필의 설정을 자동으로 옮기거나 삭제하지 않습니다. 설치 명세는 사용자당 Codex 프로필 하나를 관리하므로, 프로필을 옮길 때는 이전 `CODEX_HOME`으로 `uninstall --codex`한 다음 새 값으로 설치합니다.

`plugins/vox`는 스킬 진입점입니다. MCP·생명주기 훅 등록은 `vox install`이 맡습니다. 예전 플러그인을 함께 사용했다면 갱신하거나 비활성화해 그 플러그인의 시작 훅이 설치기 훅과 중복 실행되지 않게 합니다. Codex의 `/hooks`(App: Review hooks) 검토·승인은 사용자가 수행합니다.

| 호스트 | 설치 후 |
| --- | --- |
| Claude Code | `~/.claude.json`의 `mcpServers["vox"]`. 스킬은 `~/.claude/skills`. Claude를 재시작하면 `mcp__vox__speak`, `mcp__vox__install`이 보입니다. |
| Codex | MCP는 `$CODEX_HOME/config.toml`, 훅은 `$CODEX_HOME/hooks.json` (미지정 시 `~/.codex`). 지금 파일의 해시가 신뢰 기록과 다르거나 없으면 설치와 `vox doctor`가 `/hooks` 검토를 안내합니다. 이미 맞으면 그 문장은 나오지 않습니다. 스킬은 `~/.agents/skills`. |
| Grok | MCP는 `~/.grok/config.toml`의 `[mcp_servers.vox]`. 부작용 훅은 `~/.grok/hooks/vox.json`입니다. 지난 브리핑을 끊고 고정 알림만 말하며, 턴 브리핑 문단은 넣지 않습니다. 집 밖 폴더는 `/hooks-trust`가 필요합니다. `/mcps`로 `vox__speak`, `vox__install`을 갱신합니다. 스킬은 `~/.grok/skills`. |

로그인하면 LaunchAgent가 `vox daemon`을 띄웁니다. 오디오는 GUI 세션에서 재생됩니다.

## 명령

인자 없이 실행하면 한국어 사용법(서비스·설정·재생·설치·에이전트 연동 묶음)이 표준 출력으로 나오고 종료 코드는 0입니다. 알 수 없는 명령은 표준 에러와 종료 코드 64입니다.

```sh
vox help
vox init [--repair]
vox status [--line]
vox doctor
vox ui
vox session [off|on|list|clear]
vox skip [--all]
vox replay [n]
vox allow [id]
vox deny [id]
vox start
vox stop
vox restart
vox uninstall [--codex] [--claude] [--grok] [--gemini]
```

`vox status`는 데몬이 내려가 있어도 종료 코드 0입니다.

```text
vox 0.13.0

서비스
  프로세스      실행 중
  소켓          있음
  LaunchAgent   설치됨
  음성 런타임   준비됨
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

항목 이름과 값은 열을 맞춰 정렬합니다. 서비스 묶음의 `소켓`은 연결이 되면 `있음`, 파일만 남고 연결되지 않으면 `응답 없음`입니다. `첫 소리 지연`은 발화를 받은 때부터 첫 문장이 들리기까지의 시간이며(효과음 포함), `~/Library/Caches/vox/latency.jsonl`에 발화마다 한 줄씩 남습니다.

`vox status --line`은 상태 표시줄용 한 줄입니다. `vox 꺼짐`(데몬 소켓 응답 없음), `vox init 필요`(소켓 응답 없음 + 런타임 미준비), `vox 음소거`, `vox normal`, `vox quiet · 도우미 꺼짐`처럼 지금 가장 중요한 상태 하나를 보여 줍니다. Claude Code `statusLine`이나 claude-hud, Grok Build 상태 표시줄에 넣어 씁니다.

방해금지·마이크 연동으로 모드가 올라가 있으면 `모드  normal (지금 quiet입니다. 다른 앱이 마이크를 사용 중입니다.)`처럼 저장된 모드와 이유가 함께 붙습니다. 방해금지뿐이면 `방해금지가 켜져 있습니다.`, 둘 다면 `다른 앱이 마이크를 사용 중이고 방해금지가 켜져 있습니다.`입니다. night은 올리지 않습니다.

| 명령 | 동작 |
| --- | --- |
| `vox ui` | 설정은 모두 여기서 바꿉니다. 위 박스에 데몬·모델·첫 소리 지연, 아래 탭 네 개 — **기본**(음소거·모드·도우미 음성·방해금지·마이크 연동), **브리핑**(방식·시작 브리핑·압축 후 브리핑·진행 알림 간격), **영어**(영어 듣기·속도·수준·용어 설명·반복·영한·문장 사이 쉼), **음성**(한국어 모델·한국어 목소리·영어 모델·영어 목소리). ↑↓ 이동, ←→/Enter 변경, `Tab`/`Shift+Tab`·`1`–`4` 탭, `p` 미리 듣기, `r` 재시작, `i` 설치(둘 다 y/N 확인 뒤 기존 명령 출력 그대로), `q` 닫기. 바꾸면 바로 저장되고 다음 발화부터 적용됩니다. 도우미 음성을 꺼도 work lane은 음소거가 아니면 재생됩니다. 예전 설정 명령(`vox mute`·`vox mode`·`vox companion`·`vox dnd`·`vox mic`·`vox voice`·`vox briefing`·`vox english`)은 “이 설정은 vox ui에서 바꿔 주세요.”를 내고 종료 코드 64입니다. |
| `vox skip` | 지금 재생 중인 발화만 끊고 다음 발화는 이어서 재생합니다. `--all`이면 대기열도 비웁니다. Claude·Codex·Grok에서 새 프롬프트를 보내면 그 세션의 지난 도우미 브리핑은 자동으로 끊깁니다(결정 대기·알림·다른 세션 발화는 그대로). Grok에서 사용자가 턴을 끊으면(`StopCancelled`의 `user_interrupt`) 그 세션 브리핑도 끊습니다. |
| `vox replay` | 최근 재생한 발화 n개(1–10, 기본 1)를 오래된 순서로 다시 들려줍니다. 기록은 데몬 메모리에만 있어 재시작하면 비워집니다. |
| `vox allow` / `vox deny` | `permissionRelay`로 중계된 Claude Code 권한 요청에 답합니다. id 없이 실행하면 대기 요청이 하나일 때 도구·설명·입력 미리보기를 보여 주고 한 번 더 묻습니다. 여럿이면 id 목록을 보여 줍니다. 10분 넘은 요청은 버립니다. |
| `vox session` | 세션별 음소거입니다. `off`를 실행한 뒤 5분 안에 프롬프트를 보낸 세션이 음소거되고(그 세션의 speak·훅 알림·결정 대기 모두), `on`은 같은 방식으로 해제합니다. Claude·Codex는 “이 세션을 음소거했습니다.”를 보여 줍니다. `list`는 음소거된 세션과 대기 요청, `clear`는 모두 비웁니다. Claude Code 안에서는 `! vox session off`. `session` 없이 보낸 speak는 막지 않습니다. |
| `vox init` | 음성 런타임(uv venv·워커)과 모델을 준비합니다. 일반 실행도 어긋난 부분을 고치고 항상 워커를 띄워 확인합니다. `--repair`는 그 확인이 실패하면 venv를 다시 만들고 모델을 강제로 다시 받습니다. 호스트 배선은 `vox install`이 따로 맡습니다. |
| `vox doctor` | 진단입니다. `runtime.uv`·`runtime.venv`·`runtime.lock`·`runtime.model`·`runtime.worker`도 봅니다. 정상이 아닌 항목이 있으면 종료 코드 1입니다. 소켓 파일이 있어도 연결되지 않으면 `socket.unreachable`(복구 `vox restart`)입니다. |
| `vox start` | 있는 plist만 부트스트랩합니다. plist가 없으면 `vox install`을 안내하고 종료 코드 1입니다. 이미 실행 중이면 프로세스를 바꾸지 않습니다. |
| `vox stop` | 에이전트를 끄고 bootout 합니다. 실행 파일과 plist는 남습니다. |
| `vox restart` | 음성 탭에서 고른 모델(Ming·Supertonic) 중 아직 없는 것을 먼저 진행 상황을 보이며 받은 뒤, 실행 중이어도 에이전트를 내렸다가 다시 올립니다. 받기에 실패하면 그 엔진은 Qwen3로 읽고 재시작은 그대로 합니다. 실행 파일·plist·설정은 바꾸지 않고, 데몬 메모리의 다시 듣기 기록은 사라집니다. `brew upgrade` 후 새 바이너리를 데몬에 적용할 때 실행하며, 소스 빌드만 `vox install`로 복사합니다. |
| `vox uninstall` | 배선을 제거하고, 다이제스트가 설치 기록과 같은 실행 파일만 지웁니다. |

### Claude와 Codex의 작업 브리핑

Claude와 Codex가 현재 대화에서 직접 문장을 작성하고 MCP `speak`로 보냅니다. 별도 요약 API 키는 필요 없습니다. 실제 발화 시점과 표현은 호스트 모델의 판단에 따릅니다. `vox status`로 설정을 확인합니다.

| 시점 | 기본 동작 | `vox ui` 브리핑 탭 |
|---|---|---|
| 작업 시작 | 복잡한 요청이면 목표와 핵심 제약을 먼저 설명합니다. `complex`와 `on`은 같은 설정입니다 | 시작 브리핑: 매번·복잡한 작업·꺼짐 |
| 진행 중 | 중요한 발견이나 장애가 있을 때만 알립니다. 한 턴 안에서 진행 알림 간격은 기본 90초입니다 | 진행 알림 간격: 10초씩, 0이면 꺼짐 |
| 자동 압축 후 | 다음 사용자 입력에서 같은 작업을 이어갈 때 시작 설명 대신 확인된 진행 상황과 다음 단계를 한 번 요청합니다 | 압축 후 브리핑 |
| 작업 종료 | `summary`는 결과와 다음 행동, 기본 `explain`은 구현 이유, `learn`은 관련 개념과 예시, `review`는 위험과 검증 방법을 강조합니다 | 방식 |

추가 브리핑은 도우미가 켜진 normal·verbose 모드에서 요청합니다. 시작·복원·진행 발화가 있어도 최종 브리핑은 별도로 요청합니다. 설정 파일 키는 `briefingStart`, `briefingStartAlways`, `briefingResume`, `progressIntervalSeconds`, `briefingStyle`입니다.

### 언어별 모델

`vox ui` 음성 탭에서 한국어와 영어를 읽을 모델을 따로 고릅니다. 후보는 Qwen3(기본), Ming-3.0-tts 0.5B(또렷한 발음, 내장 목소리 `US_Emma`·`US_James`·`UK_George`·`UK_Charlotte`·`US_Stella`), Supertonic 3(`F1`–`F5`·`M1`–`M5`)입니다. 영어 모델은 영어 듣기 모드의 영어 원문에만 쓰고, 그 밖의 발화와 영한 번역은 한국어 모델로 읽습니다. 고른 모델이 없으면 화면에 “재시작 때 받음”이 보이고, `vox restart`(또는 화면의 `r`)가 받습니다(Ming 약 1.8GB, Supertonic 약 0.4GB). 모델이 없거나 합성에 실패한 문장은 Qwen3로 읽습니다. Ming은 감정·어조 지시와 빠르기를 쓰지 않고, Supertonic은 문장을 다 만든 뒤에 재생해 첫 소리가 1~3초 늦을 수 있습니다. 설정 키는 `koreanEngine`·`englishEngine`(`qwen`·`ming`·`supertonic`)입니다.

### 영어 듣기와 쉐도잉

영어 듣기도 로컬 Qwen으로 읽어 감정과 어조가 그대로 전달됩니다. `vox ui`의 영어 탭에서 켜고, 음성 탭의 영어 목소리에서 목소리를 고릅니다(`p`로 미리 듣기). 순환을 고르면 세션 순서에 따라 Vivian, Serena, Sohee, Ono Anna 중 한 명을 배정합니다.

Qwen 영어 도우미와 훅 알림에는 `englishVoice`를 사용합니다. 작업 레인의 명시적인 화자와 영한 번역의 한국어 화자는 유지합니다. normal·verbose 모드에서 별도 어조가 없는 중립 도우미 안내는 활기차게 읽습니다. 결정 요청은 예외이며, 에이전트가 지정한 우려·안도 등의 감정은 그대로 전달합니다. 합성과 미리 듣기는 이 Mac에서 처리합니다.

영어 탭의 수준(A2·B1·B2), 용어 설명(관련 기술 용어 하나를 쉬운 영어로, 기본 켜짐), 반복(영어 문장마다 한 번 더), 영한(영어 다음에 한국어 번역), 문장 사이 쉼(100ms씩, 기본 1800ms)으로 조절합니다.

영어 듣기는 기본 꺼짐입니다. 수준과 용어 설명은 호스트 모델에 전달하는 지침입니다. 반복·영한 재생·추가 쉼은 메인 도우미 브리핑에 적용하며 결정 요청은 제외합니다. 영한 모드에서는 모델이 한 요청의 첫 줄에 영어, 다음 줄에 한국어 번역을 작성합니다. 번역이 없으면 원문만 재생합니다. 반복과 영한 재생을 함께 켜면 영어 문장별로 두 번 읽은 뒤 한국어를 한 번 읽습니다.

설정 키는 `englishLevel`, `englishTerms`, `englishRepeat`, `englishBilingual`, `shadowingMs`입니다. 용어 설명은 기본 켜짐, 반복과 영한 재생은 기본 꺼짐이며 쉼은 0~5000ms(기본 1800)입니다. 영어 듣기를 꺼도 학습 설정은 보존됩니다.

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
| plist가 없거나 손상됨 | `vox install --repair` |
| 런타임·모델이 없거나 `runtime.*`가 비정상(업그레이드 뒤 잠금 변경 포함) | `vox init --repair` |
| 프로세스는 있는데 소켓이 없음 | 런타임 미준비면 `vox init`, 아니면 `vox install --repair` |
| plist는 있는데 프로세스가 없음 | `vox start` |

런타임이나 모델이 없으면 데몬은 `last-error.json`만 남기고 소켓을 열지 않은 채 대기합니다. 이때 `vox start`는 이미 실행 중이라 프로세스를 바꾸지 않습니다. `vox init`(또는 `--repair`)이 성공하면 LaunchAgent가 설치돼 있을 때 데몬을 다시 시작합니다. 다시 시작하지 못했다는 안내가 나오면 `vox restart`를 실행합니다.

전송이나 합성 실패는 `~/Library/Caches/vox/last-error.json`에 기록되고 `vox doctor`에 나옵니다. 에이전트 턴은 막지 않습니다. 설치·시작·중지에 실패하면 화면에는 경어와 안정된 코드(`app/command_failed`, `daemon/start_failed`, `daemon/stop_failed`, `daemon/run_failed`)만 나오고, 자세한 원인은 같은 파일에 남습니다.

Codex 훅은 지금 `hooks.json` 인덱스(빈 그룹을 포함한 배열 위치)의 해시가 `[hooks.state]`와 같을 때만 신뢰된 것으로 봅니다. 없거나 다르면 `hooks.codex.untrusted`와 함께 “Codex에서 /hooks를 열어 vox hook을 검토하고 신뢰하세요.”가 나옵니다. 예전 인덱스에만 같은 해시가 있어도 미신뢰입니다. `enabled = false`는 `hooks.codex.disabled`, `[features] hooks = false`는 `hooks.codex.feature_disabled`이고, 둘 다 미신뢰로 부르지 않습니다. config.toml을 읽지 못하면 `hooks.codex.config_unreadable`이며 신뢰했다고 말하지 않습니다. Grok 훅 파일이 있고 지금 폴더가 집 밖이며 `~/.grok/trusted_folders.toml`에 없으면 `hooks.grok.folder_untrusted`와 `/hooks-trust` 안내가 나옵니다. 집과 파일 시스템 루트는 신뢰된 것으로 봅니다.

## 설정

설정은 `~/.vox/config.json` 한 파일입니다(폴더 권한 `0700`). 데몬은 발화마다 이 파일을 다시 읽으므로 재시작이 필요 없습니다. 바꾸는 방법은 `vox ui`입니다. 잘못된 값은 파일을 쓰기 전에 거절되고, 저장에 실패하면 `설정을 저장하지 못했습니다.`이며 파일은 그대로입니다. JSON이 깨져 읽히지 않으면 그 발화는 기본값(모드 `normal`, 음소거 꺼짐, 도우미 음성 켜짐)으로 재생됩니다.

```sh
vox ui
vox status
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

| 키 | 의미 | 바꾸는 곳 |
| --- | --- | --- |
| `muted` | 켜면 모든 발화를 재생하지 않습니다 | `vox ui` 기본 탭 |
| `mode` | `normal` `focus` `quiet` `verbose` `night` | `vox ui` 기본 탭 |
| `companionEnabled` | 끄면 companion lane만 빠집니다 | `vox ui` 기본 탭 |
| `volumeCeilings` | 모드별 볼륨 상한. 위 표의 기본값 | `vox ui`는 이 맵을 바꾸지 않습니다 |
| `categoryVoices` | 역할 이름 → 목소리(Qwen3-TTS 화자 `sohee`·`ryan`·`aiden`·`serena`·`vivian`·`eric`·`dylan`·`ono_anna`·`uncle_fu` 또는 레거시 별칭 `F1`–`M5`). 훅이 서브에이전트·작업 레인에 안내하는 역할 목소리를 덮어씁니다. 비어 있거나 알 수 없는 역할·목소리는 아래 역할 기본값 | 설정 파일을 직접 고칩니다 |
| `voiceSpeeds` | 역할별 속도. 비어 있으면 요청의 `speed` | 설치가 비워 둡니다 |
| `earcons` | 결정 대기·주의·실패·완료 알림 앞의 짧은 효과음. 기본 켜짐, 음소거면 나지 않습니다. 45초를 넘긴 도우미 발화를 버릴 때도 완료음을 한 번 냅니다. 결정 대기·다시 듣기·작업 레인은 내지 않습니다 | 설정 파일에서 `"earcons": false` |
| `micSync` | 다른 앱이 마이크를 쓰는 동안(통화·회의) 유효 모드를 최소 quiet로 올립니다. 녹음하지 않고 사용 여부만 읽습니다(macOS 14.2+). 기본 꺼짐 | `vox ui` 기본 탭 |
| `english` · `englishSpeed` | 영어 듣기 모드. 브리핑과 고정 알림을 `englishVoice`(기본 vivian) 목소리로 읽고 `englishSpeed`(0.7–2.0, 기본 0.9)로 재생합니다. 기본 꺼짐 | `vox ui` 영어 탭 |
| `companionVoice` | 도우미 목소리를 하나로 고정합니다(Qwen3-TTS 화자 또는 `F1`–`M5`). 고정하면 세션마다 돌지 않고 훅 알림도 같은 목소리입니다. 비어 있거나 모르는 이름이면 지금처럼 세션마다 순환합니다 | `vox ui` 음성 탭(`p` 미리 듣기) |
| `nightWhisper` | night 모드에서 Qwen3-TTS `instruct`에 속삭이는 부드러운 전달 지시를 합칩니다. 기본 꺼짐 | 설정 파일에서 `"nightWhisper": true` |
| `briefingReminder` | 에이전트가 말없이 `longTurnSeconds` 넘게 걸린 턴을 끝내려 하면 Stop 훅이 한 번 되돌려 `speak` 브리핑을 요청합니다(Claude와 Grok은 `additionalContext`, Codex는 `decision: block`). 되돌린 뒤에도 말하지 않으면 기존 완료 알림이 나옵니다. quiet·night·음소거에서는 되돌리지 않습니다. 모델 호출이 한 번 늘어서 기본 꺼짐 | 설정 파일에서 `"briefingReminder": true` |
| `permissionRelay` | Claude Code 채널 권한 중계. 켜고 `claude --dangerously-load-development-channels server:vox`로 실행하면 도구 승인 요청이 vox로 중계되고 `vox allow`·`vox deny`로 답할 수 있습니다(터미널 대화상자도 그대로 열려 있고 먼저 온 답이 쓰입니다). Channels는 research preview이고, Team·Enterprise는 관리자가 `channelsEnabled`를 켜야 합니다. 기본 꺼짐 | 설정 파일에서 `"permissionRelay": true` |
| `pronunciations` | 단어 → 읽을 표기. 합성 직전에 단어 단위로 대소문자를 무시하고 바꿉니다. 사용자 항목이 없으면 `vox`·`Codex`·`Grok`·`MCP`를 `복스`·`코덱스`·`그록`·`엠씨피`로 읽습니다. 같은 단어를 적으면 그 표기가 이기고, 단어 그대로 적으면 기본 읽기를 끕니다. 파일의 기본 항목은 설치가 넣지 않습니다. 다시 듣기 기록은 원문을 유지합니다 | 설정 파일을 직접 고칩니다 |

호스트 배선은 설정 파일과 별개입니다. `vox install`이 절대 경로로 넣고, `vox install --repair`가 소유한 파일만 다시 맞춥니다. 직접 고친 파일은 다이제스트가 다르면 남습니다.

| 호스트 | 파일 | 설치 후 |
| --- | --- | --- |
| Claude Code | `~/.claude.json` | `mcpServers.vox`. Claude를 재시작 |
| Claude Code | `~/.claude/settings.json` | 시작 훅 |
| Claude Code | `~/.claude/skills/vox-install` `vox-speak` | 스킬 |
| Codex | `~/.codex/config.toml` | MCP 서버 `vox` |
| Codex | `~/.codex/hooks.json` | 시작 훅 + PermissionRequest(말하지 않음)·Stop·SessionEnd·PreCompact·PostCompact·Interrupt. 해시가 없을 때만 `/hooks`에서 신뢰 |
| Codex | `~/.agents/skills/` | 같은 두 스킬 (`vox-install`, `vox-speak`) |
| Grok | `~/.grok/config.toml` | `[mcp_servers.vox]`. `/mcps` |
| Grok | `~/.grok/hooks/vox.json` | SessionStart·UserPromptSubmit·Stop·StopFailure·Notification·PermissionDenied·PreCompact·PostCompact·StopCancelled·SessionEnd. 브리핑 문단은 넣지 않습니다. 집 밖은 `/hooks-trust` |
| Grok | `~/.grok/skills/` | 같은 두 스킬 (`vox-install`, `vox-speak`) |
| Gemini CLI (옵트인 `--gemini`) | `~/.gemini/settings.json` | `mcpServers.vox`(도구 이름 `mcp_vox_speak` / `mcp_vox_install`) + 훅 SessionStart·BeforeAgent·AfterAgent·Notification(권한)·SessionEnd·PreCompress. 스킬은 Gemini가 읽는 `~/.agents/skills/`를 공유합니다. 매 호출 확인이 번거로우면 Gemini에서 이 도구를 항상 허용으로 고르세요 |

Grok 조각은 이 형태입니다. `command`는 설치된 실행 파일의 절대 경로입니다.

```toml
# BEGIN vox-mcp
[mcp_servers.vox]
command = "/opt/homebrew/bin/vox"
args = ["mcp"]
enabled = true
startup_timeout_sec = 15
tool_timeout_sec = 120
# END vox-mcp
```

한 호스트만 다시 맞출 때는 `vox install --claude --repair`처럼 플래그를 줍니다. MCP가 이미 되면 `install` 도구에 `{ "hosts": ["claude"], "repair": true }`를 넘깁니다.

## 에이전트가 말하는 방법

시작·진행·복원 지침을 받은 경우에는 세션 ID와 함께 각각 `phase=start`, `progress`, `resume`을 사용합니다. 기본값은 `final`입니다. 사용자에게 보이는 턴이 끝날 때 `speak`를 한 번 호출합니다. 두 문장, 사용자 언어: 무엇이 바뀌었는지, 다음에 할 행동 하나. 코드를 작성·수정·분석한 턴에서는 인지 부채를 줄이고 코드 오너십을 지키도록, 다음 행동이 사용자가 직접 확인해야 할 핵심(동작 변경, 삭제, 보안·데이터 경로, 에이전트의 가정, 확인·되돌리기 방법)이 됩니다. 새 사실도 다음 행동도 없으면 도구를 생략합니다. 채팅 본문에 발화 JSON이나 HTML 주석을 넣지 않습니다.

| 필드 | 필수 | 설명 |
| --- | --- | --- |
| `text` | 예 | 800자 이하 |
| `voice` | 아니오 | Qwen3-TTS 화자(`sohee`, `ryan`, `aiden`, `serena`, `vivian`, `eric`, `dylan`, `ono_anna`, `uncle_fu`) 또는 레거시 별칭 `F1`–`M5`. `lane=companion`에서는 `companionVoice` 설정이 있으면 그 목소리를, 없으면 `session`별 순환 목소리를 쓰므로 생략합니다. 작업 레인은 전달한 목소리(역할표)를 씁니다 |
| `emotion` | 아니오 | `neutral`, `warm`, `focused`, `concerned`, `relieved`, `tired`, `excited`, `calm`, `urgent`, `curious` (기본 `neutral`). 풍부한 자연어 Qwen3-TTS `instruct`, 문장 사이 쉼, 미세한 볼륨 조절로 반영됩니다 |
| `tone` | 아니오 | 도우미 레인 전용. 200자 이하의 자연어 어조 지시(예: `"따뜻하고 경쾌하게"`). `emotion`, `speed`, `nightWhisper`와 합쳐져 Qwen3-TTS `instruct`로 전달됩니다 |
| `speed` | 아니오 | 0.7–2.0 (기본 `0.93`). `instruct`의 속도 힌트와 모델 `speed` 인자로 반영됩니다 |
| `volume` | 아니오 | 0.0–1.0 (기본 `0.85`) |
| `priority` | 아니오 | `main` (기본) 또는 `subagent` |
| `lane` | 아니오 | `companion` (기본, 관찰) 또는 `work` (사실) |
| `session` | 아니오 | 훅이 제공한 호스트 세션 ID. 세션별 음소거, 목소리 순환, 다시 듣기에 필요합니다 |
| `intent` | 아니오 | `decision`만 허용. 사용자가 결정·승인해야 작업이 이어질 때. 효과음과 함께 quiet·night·도우미 꺼짐에서도 들리고, 음소거만 막습니다. main에서만 적용됩니다 |

데몬 소켓이 응답하지 않으면 Claude·Codex의 SessionStart·UserPromptSubmit과 Grok의 SessionStart가 화면에 `vox restart` 안내(`systemMessage`)를 세션당 10분에 한 번 띄웁니다. Grok은 그 안내를 UserPromptSubmit·StopFailure·압축·SessionEnd에 남기지 않습니다. 음소거 중이거나 데몬에 전하지 못한 훅 알림(권한 요청·입력 대기·실패 등)은 Claude Code가 터미널 데스크톱 알림(`terminalSequence`, Ghostty·Warp는 OSC 777, 그 밖은 OSC 9)으로 대신 띄웁니다.

`speak`는 `status`와 유효 `mode`를 텍스트 JSON과 `structuredContent`로 돌려줍니다. `queued`는 데몬 대기열 수락, `submitted`는 구버전 데몬의 접수 확인입니다. 재생은 이후에 진행됩니다. `skipped`에는 음소거·대기열 제한·중복 등 `reasonCode`가 붙고, 음소거 상태면 `muted: true`도 반환합니다. 마이크나 방해금지로 모드가 올라갔을 때는 `reason`을 반환합니다. Claude·Codex 시작 계열 훅도 유효 모드 지침을 전달합니다.

발화가 들리지 않으면 대화에서 Vox 상태를 물어볼 수 있습니다. MCP `status`는 음소거, 도우미 음성, 유효 모드, 소켓과 런타임 준비 상태, 필요한 다음 조치를 소리 없이 반환합니다. 세션 ID를 넣으면 그 대화의 음소거도 확인합니다. MCP 연결이 끊겼을 때는 터미널에서 `vox doctor`를 실행합니다.

현재 대화의 브리핑을 다시 듣고 싶다고 요청하면 MCP `replay`가 해당 세션에서 재생한 도우미 브리핑을 최근 1~10개 찾아 대기열에 넣습니다. 대화 훅의 `session`이 필요하며 `count` 기본값은 1입니다. 터미널의 `vox replay`는 전체 기록을 대상으로 합니다.

설치가 성공하면 “설치가 끝났습니다. 이제 에이전트가 말하면 들려 드립니다.”를 한 번 말합니다(작업 레인, 완료음). 데몬이나 스피커가 없어도 설치는 성공이고, `vox doctor`에 `install/chime_unavailable`이 남습니다. 음성 런타임이 아직 준비되지 않았으면 말하지 않고 “다음으로 `vox init`을 실행해 주세요.”를 출력합니다. `vox speak` 명령은 없습니다.

서브에이전트는 사용자를 브리핑하지 않지만, 작업이 끝나면 `priority=subagent`, `lane=work`, 사실 한 줄을 한 번 말합니다.

도구 이름:

| 도구 | Claude Code | Grok | Codex | Gemini CLI |
| --- | --- | --- | --- | --- |
| `speak` | `mcp__vox__speak` | `vox__speak` | `speak` (서버 `vox`) | `mcp_vox_speak` |
| `install` | `mcp__vox__install` | `vox__install` | `install` (서버 `vox`) | `mcp_vox_install` |
| `status` | `mcp__vox__status` | `vox__status` | `status` (서버 `vox`) | `mcp_vox_status` |
| `replay` | `mcp__vox__replay` | `vox__replay` | `replay` (서버 `vox`) | `mcp_vox_replay` |

Grok은 필요하면 `search_tool` 다음 `use_tool`입니다.

MCP `install`에는 복구할 호스트만 담은 `hosts` 배열(`codex`, `claude`, `grok`, `gemini`)이 필요합니다. 결과의 `hostActions`는 재시작, Codex 훅 검토, Grok 도구 갱신을 호스트별로 알려줍니다. 런타임을 준비해야 하면 `nextStep`으로 `vox init`을 안내합니다.

Vox는 stdio MCP `2026-07-28`의 `server/discover`와 기존 `initialize` 연결을 지원합니다. Claude 채널 권한 중계(`permissionRelay`)를 켠 경우에는 중계 기능을 제공하는 기존 연결을 사용합니다. 변경 후 MCP 클라이언트를 다시 연결해 주세요.

역할별 기본 목소리는 reviewer `M2`, planner `M1`, builder `M4`, tester `F2`, explorer `F3`, optimizer `M3`, guardian `M5`, ops `F4`, specialist `F5`, 그 외 `F1`이며 각 별칭은 대응하는 Qwen3-TTS 화자로 매핑됩니다. Qwen3-TTS 화자 이름(`sohee`, `ryan`, `aiden`, `serena`, `vivian`, `eric`, `dylan`, `ono_anna`, `uncle_fu`)을 직접 지정할 수도 있습니다.

도우미 목소리는 세션마다 순환합니다. 같은 세션 ID는 같은 목소리를 유지합니다. 세션 ID가 없는 발화는 요청에 지정된 목소리 또는 기본 목소리(`F1`)로 재생하며, 고정 도우미 음성이 설정돼 있으면 그 음성을 사용합니다. 작업 레인은 역할표를 그대로 씁니다.

## 디스크

```text
/opt/homebrew/bin/vox            (Homebrew. 소스 빌드는 ~/.local/bin/vox)
~/.vox/config.json
~/.vox/runtime/                  (venv, worker.py, requirements.lock, runtime.json)
~/.vox/models/qwen3-tts-mlx/
~/Library/Application Support/vox/vox.sock
~/Library/Application Support/vox/install-manifest.json
~/Library/Application Support/vox/session-voices.json
~/Library/Application Support/vox/session-state.json
~/Library/Application Support/vox/session-mutes.json
~/Library/Application Support/vox/permissions/
~/Library/Caches/vox/daemon.pid
~/Library/Caches/vox/last-error.json
~/Library/Caches/vox/latency.jsonl
~/Library/Caches/vox/worker.log
~/Library/LaunchAgents/com.vox.tts.plist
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
