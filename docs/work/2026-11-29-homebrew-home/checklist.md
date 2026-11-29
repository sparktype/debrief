# Homebrew 바이너리 직접 실행 + ~/.debrief 설정·모델

## 계획

- Homebrew 설치(`/opt/homebrew/Cellar/debrief/...`)에서 실행하면 실행 파일을 복사하지 않고 LaunchAgent·MCP·훅이 `/opt/homebrew/bin/debrief`를 가리킨다.
- 소스 빌드(Homebrew 밖)는 지금처럼 `~/.local/bin/debrief`로 복사한다.
- 설정은 `~/.debrief/config.json` 하나, 모델은 `~/.debrief/models`. 소켓·세션 상태·권한·매니페스트는 `~/Library/Application Support/debrief`에 남긴다.
- `install`이 옛 `config.json`·`models`를 `~/.debrief`로 옮기고, 이전에 설치한 `~/.local/bin/debrief`(digest 일치)를 지운다.

## 체크리스트

- [x] paths: `executable_url_for`(Cellar → `/opt/homebrew/bin/debrief`), `config_url`·`models_directory` → `~/.debrief` (테스트 먼저)
- [x] runtime_installer: Homebrew면 복사·chmod 생략, uninstall이 Homebrew 실행 파일을 지우지 않음, 실행 파일 변경은 매니페스트 digest로 판단
- [x] runtime_installer: 옛 config·models 이동, 옛 `~/.local/bin/debrief` 정리
- [x] host_installer: 이전에 소유한 훅 항목을 새 경로 항목으로 교체(중복 방지)
- [x] host_installer: JSON MCP(Claude·Gemini) 경로만 다른 이전 설치 항목은 command만 고침
- [x] diagnostics 문구·문서(README·DEVELOPER·ONBOARDING·CLAUDE.md·CHANGELOG)
- [x] cargo test / clippy / release 빌드
- [ ] 릴리스 뒤 Homebrew 설치본으로 실제 `install --repair` 확인
