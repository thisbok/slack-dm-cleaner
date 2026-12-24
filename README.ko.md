# slack-dm-cleaner-app

[English](README.md) | **한국어**

내가 보낸 Slack DM/그룹DM 메시지를 골라서, 또는 예약해서 삭제하는 macOS 메뉴바, Windows 트레이 앱 (Rust).
Python 간단 버전은 별도 저장소 [slack-dm-cleaner](https://github.com/thisbok/slack-dm-cleaner)에 있습니다.

![삭제할 메시지를 찾아 고르는 화면 (지어낸 데이터)](docs/images/ko-main.png)

**[그림으로 보는 사용 안내](docs/guide.ko.md)**: Slack 연결, 메시지 찾기와 삭제, 자동 삭제 예약, 문제 해결

## 설치

[Releases](https://github.com/thisbok/slack-dm-cleaner-app/releases)에서 OS에 맞는 파일을 받으세요.

| OS | 파일 | 설치 |
|---|---|---|
| macOS 14.5 이상 (Apple silicon, Intel) | `SlackDMCleaner-macos.zip` | 압축을 풀고 앱을 응용 프로그램 폴더로 옮깁니다 |
| Windows 10, 11 (64비트) | `SlackDMCleaner-windows-x64.exe` | 설치 과정이 없습니다. 원하는 폴더에 두고 실행합니다 |

유료 개발자 인증서로 서명하지 않은 파일이라 처음 실행할 때 경고가 나옵니다.

- **macOS:** 경고가 나온 뒤 시스템 설정 > 개인정보 보호 및 보안에서 **그래도 열기**를 누릅니다.
- **Windows:** SmartScreen 창이 나오면 **추가 정보** > **실행**을 누릅니다.

말풍선 아이콘으로 앱을 엽니다. macOS는 메뉴바의 아이콘에서 **Open**(열기)을 누르고, Windows는 작업 표시줄 알림 영역의 아이콘을 클릭합니다. Windows에서는 아이콘이 `^` 안에 숨어 있을 수 있고, 오른쪽 클릭하면 메뉴가 나옵니다.

Windows에서는 Microsoft Edge WebView2 런타임이 필요합니다. Windows 11에는 들어 있고 Windows 10도 대부분 설치되어 있습니다. 없으면 앱이 받는 곳을 안내합니다.

로그인할 때 자동으로 켜려면 macOS는 시스템 설정의 로그인 항목에 앱을 추가하고, Windows는 `Win+R` > `shell:startup`으로 열리는 폴더에 바로가기를 넣으세요.

Slack 키를 만드는 방법은 [사용 안내](docs/guide.ko.md#1-slack-연결하기)에 있습니다. 앱은 처음에 영어로 표시되며, **Settings**(설정) 창의 **Language**에서 한국어로 바꿀 수 있습니다.

## 동작

- 창을 닫아도 메뉴바나 트레이에서 계속 실행되며, 자동 삭제는 앱이 켜져 있는 동안 실행됩니다.
- 앱이 꺼져 있거나 컴퓨터가 잠자는 동안 지난 예약은 다음에 켜지거나 깨어난 뒤 한 번 실행됩니다.
- 자동 삭제가 켜져 있으면 앱을 시작할 때 창을 열지 않습니다. 앱을 한 번 더 열면 창이 나옵니다.
- 지난 자동 삭제에 문제가 있었으면 아이콘 옆에 `!`가 표시되거나(macOS) 아이콘이 빨갛게 바뀝니다(Windows).
- 전체 기간을 조회해 내 메시지가 0개였던 대화는 목록에서 숨깁니다. **메시지 0개인 대화 숨기기**를 끄면 다시 보입니다.
- 상대방의 메시지는 지울 수 없고, 삭제는 되돌릴 수 없으며, 첨부 파일 자체는 Slack에 남습니다.

## 성능과 요청 한도

속도는 이 프로그램이나 언어가 아니라 [Slack의 요청 한도](https://docs.slack.dev/apis/web-api/rate-limits)로 정해집니다. 한도는 워크스페이스, 앱, API 메서드별로 1분 단위로 계산됩니다.

| 작업 | Slack 한도 | 이 프로그램 |
|---|---|---|
| 메시지 삭제 (`chat.delete`) | 분당 50회 이상 | 1.2초에 1개 = **초당 약 0.83개, 분당 최대 50개** |
| 메시지 조회 (`conversations.history`) | 분당 50회 이상 | 1회에 최대 200개, 대화 4개 동시 조회 |
| 스레드 답글 조회 (`conversations.replies`) | 분당 50회 이상 | 내 답글이 있을 수 있는 스레드마다 1회 이상 |
| DM 목록 (`conversations.list`) | 분당 20회 이상 | 1회에 최대 200개 |
| 상대 이름 (`users.info` / `users.list`) | 분당 100회 / 20회 이상 | 상대가 50명 이하면 한 명씩 4개 동시, 넘으면 한꺼번에 조회 |

삭제에 걸리는 최소 시간 (요청 간격으로 계산한 값):

| 메시지 | 시간 |
|---|---|
| 100개 | 약 2분 |
| 1,000개 | 약 20분 |
| 10,000개 | 약 3시간 20분 |

- 메시지는 하나씩 삭제합니다. Slack에는 내 DM을 한꺼번에 지우는 API가 없습니다.
- 한도를 넘으면(HTTP 429) Slack이 알려준 시간만큼 기다렸다가 자동으로 이어서 진행합니다.
- 네트워크나 서버 오류는 2, 4, 8, 16초 간격으로 다시 시도하고, 5번 실패하면 오류로 처리합니다.
- 조회 시간은 메시지 수보다 스레드 수에 크게 좌우됩니다. 내 답글이 없는 것이 확실한 스레드는 건너뜁니다.
- 위 한도는 직접 만든 내부용 Slack 앱 기준입니다. Marketplace 승인 없이 외부에 배포한 앱은 메시지 조회가 분당 1회, 1회 15개 수준으로 제한되므로, 각자 자기 워크스페이스에 앱을 만들어 사용하세요.

## 저장되는 데이터

| | macOS | Windows |
|---|---|---|
| 키 | 키체인 (`slack-dm-cleaner`) | 자격 증명 관리자 (`slack-dm-cleaner`) |
| 데이터 폴더 | `~/Library/Application Support/slack-dm-cleaner/` | `%LOCALAPPDATA%\SlackDMCleaner\` |

데이터 폴더에 저장하는 것: 계정 ID, 대화별 개수, 예약(대화 이름 포함), 마지막 실행 결과, 선택한 언어. 메시지 내용은 저장하지 않습니다.

macOS에서는 Python 버전과 위치와 형식이 같아 키와 예약이 이어집니다. 예약이 겹치지 않도록 **둘을 동시에 켜 두지 마세요.**

## 개발

```sh
cargo test                    # 가짜 Slack 서버로 테스트
cargo test -- --ignored       # 실제 HTTPS 연결(인터넷 필요)과 시스템 키 저장소 확인
cargo run --features demo     # 가짜 Slack으로 앱 실행 (실제 키와 Slack을 쓰지 않음)
./build.sh                    # macOS: dist/SlackDMCleaner.app 생성
cargo build --release         # Windows: target\release\slack-dm-cleaner.exe 생성
```

Rust 1.92 이상이 필요하고, macOS는 Xcode 명령줄 도구, Windows는 Visual Studio C++ Build Tools도 필요합니다.

GitHub Actions가 PR과 `main` 푸시마다 두 OS에서 테스트하고 빌드합니다. 릴리스하려면 커밋을 `main`에 푸시한 뒤 `v0.1.0` 같은 태그를 올리세요. 다시 빌드하지 않고, 그 커밋의 `main` 빌드가 만든 파일을 Releases에 게시합니다.

| 파일 | 내용 |
|---|---|
| `src/slack.rs` | API 호출, 재시도, 요청 한도 대기 |
| `src/dm.rs` | DM 목록, 메시지 찾기, 삭제 |
| `src/store.rs` | 키, 파일, 예약 시각 계산 |
| `src/platform.rs` | macOS와 Windows의 차이 |
| `src/app.rs` | 작업 실행과 자동 삭제 |
| `src/main.rs` | 메뉴바, 트레이, 창 |
| `src/lang.rs`, `lang/` | 언어팩 |
| `ui.html` | 화면 |
| `tests/ui.js` | 가짜 Slack으로 실제 창을 확인하는 테스트 |

### 언어 추가

코드에는 영어 문구를 쓰고, 언어팩에서 그 문구의 번역을 찾습니다. 언어팩에 없는 문구는 영어로 표시됩니다.

1. `lang/ko.json`을 `lang/ja.json`처럼 복사해 값을 번역합니다. `{n}`처럼 중괄호로 묶인 이름은 그대로 둡니다.
2. `src/lang.rs`의 `FILES`에 한 줄을 추가합니다.
3. `cargo test`를 실행하면 빠진 문구, 쓰지 않는 문구, 잘못된 중괄호 이름을 알려줍니다.

## 라이선스

[MIT](LICENSE)
