# 01. DX 및 코어 매크로·CLI 설계 (hyve)

> CLI 범위와 개발 리로드 계약은 **확정**입니다. 기존 DX 제안과 Phase 컷은 각 절의 상태를 따릅니다. 기준일 2026-11-26

`hyve`의 목표는 그래픽 엔진, CLI, 네이티브 툴, 백엔드(`orbic`), UI(`serge`) 등 **어떤 종류의 Rust 프로젝트를 작성하든 파편화된 서드파티 크레이트 조립 없이 단일 코어와 단일 CLI 도구로 즉시 개발을 시작**하게 하는 것입니다. 범용 원칙은 `hyperish/docs`의 `01-dx-principles.md`를 따릅니다. (UI 뷰 마크업 DSL은 [`serge`](https://github.com/hyperish/serge)가 전담합니다.)

## 1. 범용 코어 DX: 모델 · 검증 · 설정 · 상태 · 에셋

- **단일 `#[model]` 선언으로 직렬화·검증·스키마 일원화**:
  - `serde`, `validator`, 스키마 리플렉션 크레이트를 따로 붙이지 않고 `#[model]`과 `#[validate(...)]`만으로 고성능 직렬화(`hyve-serde`), 구조적 검증(`hyve-validate`), 범용 스키마 메타데이터를 한 번에 얻습니다.
- **시작 시점 환경 설정 검증 (`hyve-config`)**:
  - `.env`, `hyve.toml`, 환경 변수를 `#[model]` 구조체로 읽어 앱 시작 즉시 검증합니다.
  - 우선순위는 CLI 인자 > 환경 변수 > `.env` > `hyve.toml` > 모델 기본값이며, 뒤의 원천은 앞의 값을 덮지 못합니다(제안).
  - 모델 기본값은 설정 모델의 `Default` 구현입니다. `Default`가 없는 모델은 모든 필드가 원천 중 하나에 있어야 합니다(제안).
  - `hyve.toml`은 최상위 테이블로 소유자를 나눕니다. `[app]`은 앱의 설정 모델 필드이고, `[hyve]`·`[orbic]`·`[serge]`는 각 프레임워크와 도구가 읽는 설정입니다. CLI 인자는 `--set <필드>=<값>` 형태로 `[app]`의 값을 덮습니다(제안).
  - 환경 변수 이름은 필드명의 SCREAMING_SNAKE_CASE에 앱이 정한 접두어를 붙입니다. 접두어는 `hyve.toml`의 `[hyve] env_prefix`로 정하고 기본값은 `APP`입니다(`fps` → `APP_FPS`). 프레임워크가 읽는 변수는 `HYPERISH_` 접두어를 씁니다(`hyperish/docs` `06-naming-conventions.md` §1). 검증에 실패하면 어느 원천의 어느 키가 틀렸는지 알립니다(제안).
  - **로더 세부 (제안, 2026-11-24)**: 뒤의 원천은 앞의 원천이 준 최상위 필드를 통째로 덮습니다. `hyve.toml`은 작업 디렉터리나 그 위로 가장 가까운 디렉터리에서 찾고 `.env`는 그 옆에서 읽습니다. 키는 Rust 필드 이름입니다. 환경 변수와 `--set` 값은 문자열 필드면 그대로, 그 밖의 필드면 TOML 값(`144`, `true`, `["a", "b"]`, `{ width = 800 }`)으로 읽습니다. 접두어가 맞지만 필드가 없는 환경 변수는 다른 프로그램과 공유하는 이름일 수 있어 무시하고, `[app]`의 모르는 키, 모르는 최상위 테이블, `--set`의 모르는 필드는 오류(오타 제안 포함)입니다. `--set`은 최상위 필드만 받습니다. 프레임워크·도구는 자기 테이블(`[orbic]` 등)을 같은 로더로 읽고, 그 환경 변수 접두어는 `HYPERISH_<테이블>`(`HYPERISH_ORBIC_DIALECT`)이며 `--set`은 `[app]`에만 적용됩니다. `hyve.toml`은 TOML 1.0의 부분집합을 받고 여러 줄 문자열·날짜와 시각·테이블 배열(`[[...]]`)은 지원하지 않는다는 진단을 냅니다.
- **플랫폼 중립 반응형 상태 (`signal(init)`)**:
  - UI뿐 아니라 범용 애플리케이션·시뮬레이션·엔진 상태 그래프에서도 직관적인 `signal(0)`을 동일하게 사용합니다.
- **컴파일 타임 에셋 검증 (`asset!`)**:
  - 파일·셰이더·설정 리소스 경로 오타를 컴파일 타임에 잡아냅니다.

### 개념 스케치 (제안)

```rust
use hyve::prelude::*;

// 1) 모델 + 데이터 검증 + 환경 설정 스키마를 한 번에 선언
#[model]
pub struct EngineConfig {
    #[validate(len = 1..=64)]
    pub app_name: String,
    #[validate(range = 30..=240)]
    pub max_fps: u32,
}

#[hyve::test]
async fn config_and_reactive_state_work() -> HyveResult<()> {
    // 2) 설정 로드 시점에 즉시 Validation 수행
    let cfg = config::load::<EngineConfig>()?;
    let fps = signal(cfg.max_fps);
    let default_shader = asset!("/shaders/pbr.wgsl");

    fps.set(120);
    assert_eq!(fps.get(), 120);
    assert!(default_shader.exists());
    Ok(())
}
```

## 2. 올인원 개발 환경 CLI (`hyve` — Bun 포지션)

Node.js에서 `npm` + `vite` + `vitest` + `eslint`를 따로 설치·설정하던 것을 `bun` 하나로 통합했듯, Rust에서 `cargo` + `cargo-watch` + `trunk` + `wasm-bindgen` + `cargo-nextest` + `clippy`를 개발자가 직접 조합하지 않도록 `hyve` CLI가 **Cargo 워크스페이스 위에서 동작하는 올인원 슈퍼셋 진입점**을 제공합니다.

| 명령 | 역할 (Bun 대응) | 동작 방향 (제안) |
|---|---|---|
| `hyve init` | 프로젝트·크레이트 초기화 (`bun init` / `create`) | 풀스택(`orbic`+`serge`), UI 단독(`serge` 웹/네이티브), 백엔드 단독(`orbic`) 스타터 템플릿을 즉시 생성하고 수 분 내 실행 가능한 기본 예제를 포함 |
| `hyve dev [--web] [--native]` | 로컬 개발 환경 실행 (`bun --hot` / dev server) | 워크스페이스의 로컬 개발 환경을 시작하고 소스 변경을 반영합니다. Phase 1에서는 `orbic` 서버를 재기동하고 `serge` 웹 페이지를 새로 고칩니다. 상태 보존 핫리로드는 Phase 2입니다. |
| `hyve lint` | 정적 검사·포맷·규약 검증 | `rustfmt`/`clippy`뿐 아니라 하이퍼리쉬 워크스페이스 규약(각 레포 린트 플러그인 포함), 코어 경계 위반(코어에 어댑터 타입 유입 등), API 스키마 호환성을 함께 진단 |
| `hyve test` | 통합 고속 테스트 러너 (`bun test`) | 단위 테스트, proc macro 전개·컴파일 타임 오류 스냅샷 테스트, 어댑터 계약 테스트를 단일 러너로 일괄 고속 실행 |
| `hyve build` | 타깃별 프로덕션 빌드·패키징 (`bun build`) | `orbic` 서버 바이너리, `serge` 웹 번들(WASM/SSG), `serge` 네이티브 앱 번들 패키징(`codegen` 및 `asset!` 번들링 선행 포함; macOS `.app`/`.dmg`·Windows `.msi`/`.exe`·Linux `AppImage`/`.deb`·iOS `.ipa`·Android `.apk`/`.aab` 스토어 패키징·코드 사이닝·델타 자동 업데이터는 Phase 2~3 단계적 확장) |
| `hyve codegen` | 단독 코드 생성 (보조 명령) | `hyve build`나 `hyve dev` 내부에서 자동 실행되는 `codegen` 단계만 단독으로 실행할 때 사용하는 보조 명령(IDE 자동완성 갱신, 외부 스키마·바인딩 사전 생성 및 점검용) |

> 이 표가 `hyve` CLI 대표 명령의 기준 목록입니다. `codegen`은 별개의 독립 워크플로가 아니라 `build`·`dev` 파이프라인에 기본 포함되는 선행 단계이며, 전체 컴파일 없이 생성 코드만 갱신·검증할 때 `hyve codegen`으로 단독 호출합니다.

### CLI 공통 계약 (제안, 2026-11-24)

- 로컬 개발 명령과 프레임워크 단계 이름을 `dev`로 통일했습니다(2026-11-26). 기존 스크립트의 `hyve preview`는 `hyve dev`로 바꿉니다. 워크스페이스에 예전 개발 단계만 제공하는 도구가 있으면 `hyve dev`는 시작 전에 해당 도구의 갱신을 안내합니다.
- `hyve init notes-app`으로 앱을 만들고 그 디렉터리에서 `hyve test`를 실행하면 노트 한 건을 SQLite에 저장하고, 빈 제목을 거부하고, 목록에 저장한 한 건만 있는지 검사합니다. CI는 공개 레지스트리 의존성과 형제 소스 의존성을 각각 사용합니다.
- 모바일 패키지 형식은 `apk`, `aab`, `ios-sim`, `ipa`입니다. `hyve init`에서 iOS를 고른 UI 프로젝트에는 Xcode 프로젝트와 공유 스킴이 포함됩니다(2026-12-02부터 고른 경우에만). [빌드 도구와 서명 설정](03-adapters-and-pipeline.md)
- 아직 구현되지 않은 명령이나 옵션은 성공으로 끝내지 않습니다. 미구현임을 알리고 0이 아닌 종료 코드로 끝납니다.
- `hyve test`, `hyve build`, `hyve lint`의 종료 코드는 실제 결과를 따릅니다. 대상 워크스페이스를 찾지 못하면 오류입니다.
- `hyve init`은 기존 파일을 덮어쓰지 않습니다. 대상 위치에 파일이 있으면 중단하고, 덮어쓰기는 명시한 옵션으로만 합니다.
- 알 수 없는 템플릿 이름과 옵션은 오류입니다.
- **Phase 1의 이름**: `hyve init --template <이름>`의 템플릿은 `fullstack`, `serge-app`, `orbic-service` 셋입니다. 덮어쓰기 옵션은 `--force`입니다. UI가 도는 곳은 `--platforms <web,desktop,ios,android>`로 고릅니다(2026-12-02, 제안). `hyve dev`는 `--web`과 `--native`로 UI 타깃을 고르고, 둘 다 없으면 `init`이 프로젝트에 적어 둔 대상을 띄웁니다. 템플릿이 적는 `hyve`·`orbic`·`serge` 버전 요구는 그 CLI 릴리스와 함께 검증한 버전입니다.
- **`init` 구현 (제안, 2026-11-25; 무엇을 만들지 정하는 방법은 아래 "`init`이 묻는다"가 대신함)**: 대상은 `<path>`이고 패키지 이름은 그 디렉터리 이름입니다(영문자로 시작하고 영문자·숫자·`-`·`_`만, 아니면 `2`). 템플릿이 쓸 파일 중 이미 있는 것이 하나라도 있으면 그 목록을 알리고 아무것도 쓰지 않은 채 `1`로 끝나며, `--force`는 그 파일들을 덮어씁니다. 템플릿이 쓰지 않는 파일은 건드리지 않습니다. 세 템플릿은 모두 패키지 하나짜리 워크스페이스이고 같은 예제(노트 목록)를 씁니다. `fullstack`은 고른 플랫폼의 UI, `#[server]` 함수, 백엔드 실행 파일(`<이름>-server`, `[package.metadata.orbic.server]`, `server` 피처)과 SQLite 마이그레이션, `hyve.toml`의 `[serge] api_proxy`·`[orbic] dialect`·`database_url`을 담습니다. `serge-app`은 카운터 UI만, `orbic-service`는 HTTP 라우트와 DB만(`server` 피처가 기본) 담습니다. 서버는 `Db::from_config()`로 붙고 시작할 때 마이그레이션을 적용하므로 `hyve dev`(로컬 DB)와 `cargo run`(`database_url`) 모두 바로 돕니다. 적는 버전은 `hyve`는 CLI 자신의 버전, `orbic`·`serge`는 그 CLI와 함께 검증한 버전, `wasm-bindgen`은 `serge`가 고정한 버전이며 모두 정확한 버전 요구(`=`)입니다.
- **풀스택 앱 테스트**는 `hyve test`로 실행합니다. 테스트 대상으로 선택한 패키지의 `[package.metadata.orbic.server]`에 선언된 `features`를 켜므로 기본 템플릿의 노트 생성·입력 검증·목록 조회가 함께 실행됩니다.
- **`init`이 묻는다 (확정, 2026-12-02)**: 사용자가 0.1.2의 `hyve init`을 써 보고 정했습니다. "내가 web플젝인지, 서버인지도 모르는데 냅다 ios빌드랑 server 코드가 들어가있는데? 적어도 vite create처럼 시작할때 repl로 묻기라도 하든가", "hyve init, hyve dev하면 바로 되어야지". 그래서 `hyve init`은 무엇을 만들지 시작할 때 묻고, 고르지 않은 것은 쓰지 않으며, 만든 뒤에는 옵션 없는 `hyve dev`가 고른 것을 띄웁니다. 0.1.2까지는 묻지 않고 `fullstack`을 골랐고 UI 프로젝트마다 `ios/` 폴더를 넣었습니다. 아래 세부는 제안입니다.
  - **질문 (제안)**: 터미널에서 실행하면 주지 않은 것만 차례로 묻습니다. ① 프로젝트 이름(경로를 주지 않았을 때. 그 이름의 폴더를 새로 만들고, `.`은 지금 폴더) ② 무엇을 만드는가: 풀스택 앱(UI와 API 서버) / UI 앱 / API 서버 ③ UI가 도는 곳(UI가 있을 때, 여러 개): 웹 / 데스크톱 / iOS / Android. 화살표·`j`/`k`·숫자로 고르고, 여러 개는 스페이스로 켜고 끕니다. Esc나 Ctrl-C는 아무것도 쓰지 않고 끝냅니다.
  - **옵션 (제안)**: 질문마다 같은 답을 주는 옵션이 있습니다. `<path>`, `--template fullstack|serge-app|orbic-service`, `--platforms <web,desktop,ios,android>`, 그리고 묻지 않고 기본값을 쓰는 `--yes`(`-y`). 옵션으로 준 것은 묻지 않습니다. `orbic-service`에 `--platforms`를 주면 오류입니다.
  - **묻지 못할 때 (제안)**: 표준 입력이나 표준 출력이 터미널이 아니면(스크립트, CI) 묻지 않고 질문의 기본값을 씁니다. 기본값은 풀스택 앱, 웹입니다. 경로도 없으면 지금 폴더에 만듭니다(0.1.2와 같음). 무엇을 골랐는지는 결과에 적습니다.
  - **고른 것만 쓴다 (제안)**: 웹은 브라우저 진입점과 `wasm-bindgen` 의존성과 `[package.metadata.serge] web = true`를, 데스크톱은 `src/main.rs`와 `[package.metadata.packager]`와 `desktop = true`를, iOS는 `ios/` 폴더와 `[package.metadata.ios]`와 `src/main.rs`를(iOS 앱도 그 실행 파일입니다), Android는 `android_main`과 `[package.metadata.android]`를 씁니다. 고르지 않은 플랫폼의 파일·설정·의존성은 쓰지 않습니다. 나중에 플랫폼을 더하는 명령은 아직 없습니다(README가 손으로 더하는 법을 안내).
  - **옵션 없는 `hyve dev` (제안)**: UI 앱에서는 `web = true`면 페이지를, `desktop = true`면 데스크톱 창을 띄웁니다. 이 둘은 `init`이 `[package.metadata.serge]`에 적습니다. `desktop`이 없는 예전 프로젝트는 지금처럼 실행 파일이 있으면 창을 띄웁니다. 이 규칙은 `serge`의 `dev` 단계가 지킵니다(serge 0.1.2는 `desktop`을 모르므로 창을 띄우려다 못 띄웠다고 알리고 페이지는 계속 띄웁니다).
- **터미널 출력 (확정, 2026-12-02)**: 같은 날 사용자가 "hyve init했을때 뭔 에러난줄 알았네.. 터미널 메시지 이쁘게 컬러링도하고 레이아웃도 하고 안하냐?", "cli 사용성 vite나 yay의 반이라도 따라가봐라"라고 정했습니다. 명령의 출력은 색과 배치로 읽히게 만듭니다. 아래 세부는 제안입니다.
  - **색 (제안)**: 그 출력이 터미널로 갈 때만 색을 씁니다. `NO_COLOR`가 비어 있지 않으면 쓰지 않습니다. 파이프와 파일로 가는 출력에는 이스케이프가 없습니다. 뜻은 색 없이도 같아야 하므로 기호와 낱말을 함께 씁니다(`✔`, `error:`).
  - **배치 (제안)**: 결과는 한 줄 요약, 빈 줄, 다음에 칠 명령의 순서입니다. 경로는 지금 폴더 기준으로 짧게 적습니다. 오류는 `error:` 한 줄과 `help:` 한 줄입니다.
  - **도움말 (제안)**: `hyve`만 치면 명령 목록을 보여 주고 `0`으로 끝납니다(0.1.2는 도움말 뒤에 `error: missing command`를 붙였습니다). `hyve --help`는 명령마다 한 줄, `hyve <명령> --help`는 그 명령의 옵션을 보여 줍니다.
  - **`hyve dev`의 화면 (제안)**: 0.1.2의 `hyve dev`는 프레임워크 단계와 Cargo의 출력을 그대로 흘려서, 첫 화면이 `Compiling` 수백 줄과 단계끼리 빌드 잠금을 기다린다는 줄로 덮였습니다. 표준 오류가 터미널일 때 `hyve`가 단계들의 출력을 받아서 다시 그립니다.
    - Cargo의 진행 줄(`Compiling`, `Downloading`, `Blocking`, `Finished`처럼 동사가 열두 칸에 맞춰진 줄)과 `rustup`의 `info:` 줄은 쌓지 않고, 맨 아래 한 줄(도는 표시, 어느 단계인지, 지금 하는 일, 걸린 시간)로만 보여 주다가 끝나면 지웁니다.
    - 그 밖의 줄은 하나도 버리지 않습니다. 컴파일 경고와 오류, 단계의 알림, 앱이 찍는 줄을 그대로 보여 주고 앞에 어느 단계의 줄인지(`orbic`, `serge`, `hyve`)를 붙입니다. 주소는 눈에 띄게 하고, 홈 폴더 아래의 경로는 `~`로 줄입니다. 줄의 뜻을 해석하지는 않습니다.
    - 색을 쓸 수 있으면 단계에 `CARGO_TERM_COLOR=always`를 주어 컴파일 오류의 색을 지킵니다.
    - 버리지 않는다는 규칙의 예외가 하나 있습니다. 이 화면에서는 단계에 `CARGO_FUTURE_INCOMPAT_REPORT_FREQUENCY=never`를 주어, 의존성이 훗날의 Rust에서 거부될 코드를 쓴다는 Cargo의 끝맺음 알림을 끕니다. 첫 실행에서 이 알림은 설치 중인 도구(`wasm-bindgen-cli`의 의존성)에 대한 것이라 사용자가 고칠 수 없습니다. `cargo report future-incompatibilities`와 `hyve dev --verbose`에서는 그대로 보입니다.
    - `hyve dev --verbose`와 터미널이 아닌 출력(파이프, CI 로그)은 0.1.2처럼 모든 줄을 그대로 흘립니다.
    - 하지 않는 것: 단계가 "준비됨"을 기계가 읽는 형식으로 알리는 약속은 아직 없어서, 주소를 모아 한 표로 보여 주지는 않습니다. 첫 실행이 `orbic-cli`·`serge-cli`를 컴파일하는 시간은 화면으로 줄지 않습니다(결정 기록 #7). `wasm-bindgen-cli`는 아래 "미리 빌드한 실행 파일"대로 내려받습니다(제안, 2026-12-03).
  - **프롬프트를 그리는 방법 (제안)**: 키 입력과 색, Windows 콘솔 처리는 `console` 크레이트 하나에 맡기고 질문 화면은 직접 그립니다. 고른 기준은 Windows에서 동작할 것, 터미널 없이도 같은 답을 옵션으로 줄 수 있을 것, `cargo install hyve`가 눈에 띄게 느려지지 않을 것입니다.
- **설치 (확정, 2026-12-01)**: `cargo install hyve`가 실행 파일 `hyve`를 설치하고, 설치한 직후 `hyve init`이 동작합니다. 사용자가 "hyve cli는 cargo install hyve하면 바로 hyve init이 되어야하는거 아니냐?"라고 정했습니다. 0.1.1까지는 실행 파일이 `hyve-cli` 패키지에만 있어서 `cargo install hyve`가 "설치할 바이너리가 없다"는 오류로 끝났습니다.
  - **방식 (제안, 2026-12-01)**: `hyve` 패키지가 실행 파일 `hyve`를 가집니다. 명령의 구현은 라이브러리 `hyve-cli`에 두고, `hyve`의 `cli` 피처가 그것에 의존합니다. `cargo install hyve`가 옵션 없이 되려면 이 피처가 기본으로 켜져 있어야 합니다.
  - Cargo는 의존성을 타깃이 아니라 패키지 단위로 풉니다. 그래서 `hyve`를 라이브러리로 쓰는 쪽이 기본 피처를 그대로 두면 명령의 의존성(`hyve-update`, `ring`, `qbsdiff`, `rayon`, `tempfile` 등 26개 패키지)을 함께 컴파일합니다. 라이브러리로 쓸 때는 `default-features = false`로 적습니다(`cargo add hyve --no-default-features`). `hyve init`의 템플릿과 `orbic`·`serge`는 그렇게 적고, 생성한 앱의 `Cargo.lock`에 `hyve-cli`가 없는지 CI가 확인합니다. wasm32에서는 `cli`를 켜도 명령이 빌드되지 않습니다.
  - `hyve-cli` 패키지는 0.1.2부터 실행 파일이 없는 라이브러리입니다. `cargo install hyve-cli`는 설치할 것이 없다고 답합니다. 0.1.1의 `hyve-cli`를 설치해 둔 곳에서는 Cargo가 같은 이름의 실행 파일을 덮어쓰지 않으므로 `cargo uninstall hyve-cli`를 먼저 실행합니다.
- **종료 코드와 Phase 1 옵션 (제안, 2026-11-24)**: `0` 성공, `1` 실패(작업 실패·워크스페이스 없음; 실행한 `cargo`가 실패하면 그 종료 코드를 그대로 씀), `2` 알 수 없는 명령·옵션·템플릿, `3` 이 릴리스에 없는 명령·기능. 대상 워크스페이스는 작업 디렉터리를 감싸는 Cargo 워크스페이스(`cargo metadata`)입니다. `hyve test [-p <패키지>]... [--release] [-- <테스트 인자>...]`는 `cargo test --workspace`(또는 고른 패키지)를, `hyve build [-p <패키지>]... [--debug]`는 기본이 최적화 빌드인 `cargo build`를 실행합니다. 멤버가 `orbic`·`serge`에 직접 의존하면 `build`와 `codegen`은 아래의 프레임워크 단계를 호출합니다(`build`는 프레임워크가 `build` 단계를 제공할 때만 그것을 먼저 실행하고 `cargo build`로 이어감). 프레임워크 의존이 없는 워크스페이스의 `codegen`(`--check` 포함)은 할 일이 없어 성공합니다.
- **프레임워크 단계 호출**: `hyve`와 `hyve-cli`는 `orbic`과 `serge`를 링크하지 않습니다(의존 방향은 `orbic`, `serge` → `hyve`). 각 프레임워크는 자기 단계를 `hyve-<프레임워크>` 실행 파일(`hyve-orbic`, `hyve-serge`)로 제공하고, `hyve`는 대상 워크스페이스가 의존하는 프레임워크의 실행 파일을 같은 하위 명령 이름으로 호출합니다(`hyve codegen` → `hyve-orbic codegen`). `hyve`는 먼저 각 실행 파일에 제공하는 단계 목록을 물어(`hyve-<프레임워크> stages`) 제공하는 단계만 `orbic`, `serge` 순서로 호출하고, 버전은 실행 파일이 알려 준 값과 워크스페이스 `Cargo.lock`의 프레임워크 버전을 비교합니다. 실행 파일이 없거나 워크스페이스가 쓰는 프레임워크 버전과 다르면 설치 방법을 알리고 오류로 끝냅니다(`hyve dev`는 아래 "없는 도구의 설치"대로 직접 설치합니다). 하위 프로세스의 종료 코드가 0이 아니면 `hyve`도 실패합니다.
  - **세부 (제안, 2026-11-24)**: `hyve-<프레임워크> stages`의 출력은 첫 줄이 그 실행 파일의 프레임워크 버전이고, 이어서 한 줄에 하나씩 제공하는 단계 이름입니다. 단계는 워크스페이스 루트에서 `hyve-<프레임워크> <단계> [옵션]`으로 실행하며 `hyve codegen --check`의 `--check`를 그대로 넘기고, 실패하면 그 종료 코드로 끝납니다. `hyve build --debug`는 `build` 단계에 `--debug`를, `hyve dev`는 `--web`·`--native`를 그대로 넘깁니다(둘 다 없으면 옵션 없이 호출하고, 단계가 워크스페이스의 대상을 모두 띄웁니다). `dev`를 제공하는 실행 파일이 하나도 없으면 "개발 환경을 실행할 프레임워크가 없음" 오류로 끝납니다(2026-11-25). `stages`는 그 워크스페이스에서 제공하는 단계를 답합니다(예: `hyve-orbic`은 서버를 선언한 패키지가 있을 때만 `dev`를 답함). 단계 이름은 `-`로 시작하지 않습니다. 그래서 실행 파일을 직접 쓸 때를 위해 `--version`(`-V`)은 `hyve-<프레임워크> <버전>` 한 줄을, `--help`(`-h`)는 사용법을 표준 출력에 쓰고 0으로 끝납니다. 뒤에 다른 인자가 붙으면 사용 오류(`2`)입니다(제안, 2026-11-25).
  - **`dev`의 동시 실행 (제안, 2026-11-25)**: `dev` 단계는 오래 도는 서버와 창이라 순서대로가 아니라 한꺼번에 띄웁니다. 각 단계의 표준 입력은 `hyve`가 쥔 파이프이고 환경 변수 `HYVE_STAGE_LIFELINE=stdin`으로 이를 알립니다. 이 표식을 본 도구는 표준 입력이 닫히면(`hyve`가 멈추게 하거나 `hyve`가 끝나면) 자기가 띄운 서버와 창을 정리하고 끝납니다. 진행 중이던 `cargo build`는 끝날 때까지 돌고 그 결과는 다음 실행에 쓰입니다. 어느 단계든 끝나면(실패, 또는 창을 닫아 성공으로 끝남) 개발 세션이 끝납니다. `hyve`는 나머지의 표준 입력을 닫고 5초 안에 끝나지 않는 것만 강제 종료한 뒤 그 단계의 종료 코드로 끝납니다. 그래서 도구는 실행할 서버나 UI가 있을 때만 `stages`에 `dev`를 답합니다. 이 규칙은 다른 단계의 "순서대로 실행하고 실패하면 그 종료 코드로 끝냄"을 `dev`에서만 바꾼 것입니다. 도구 프로세스를 직접 강제 종료하면 그 도구가 띄운 프로세스가 남을 수 있습니다(신호 처리는 `unsafe` 없이 할 수 없어 표식으로 대신함). 버전은 워크스페이스 `Cargo.lock`의 그 프레임워크 패키지 버전과 문자열로 비교하고, `Cargo.lock`이 없으면 `cargo metadata`로 만든 뒤 읽습니다. 설치 안내는 `cargo install <프레임워크>-cli --version =<버전>`입니다(실행 파일을 담은 패키지가 `orbic-cli`, `serge-cli`).
  - **없는 도구의 설치 (2026-12-02)**: `hyve dev`는 필요한 도구가 없으면 직접 설치합니다. 대상은 프레임워크 도구 둘(`orbic-cli`, `serge-cli`)과 웹 빌드에 필요한 둘(Rust 타깃 `wasm32-unknown-unknown`, `wasm-bindgen-cli`)입니다. `hyve dev --no-install`은 설치하지 않고, 설치 명령을 알리고 오류로 끝냅니다. 여기까지가 확정입니다([결정 기록](04-open-questions.md) #3). 아래 세부는 제안입니다([결정 기록](04-open-questions.md) #4).
    - **어디에**: `hyve`만 쓰는 폴더에 설치합니다. `<CARGO_HOME>/hyve-tools/<패키지>-<버전>/`이고, `CARGO_HOME`이 없으면 홈 폴더의 `.cargo`를 씁니다. 실행하는 명령은 `cargo install <패키지> --version =<버전> --locked --root <그 폴더>`입니다. 다만 아래 "미리 빌드한 실행 파일"이 있으면 컴파일하지 않고 내려받아 같은 자리(`<그 폴더>/bin/`)에 둡니다(제안, 2026-12-03). PATH에 실행 파일을 두지 않으므로 사용자가 설치해 둔 도구를 바꾸지 않습니다. 지우려면 그 폴더를 지웁니다. Rust 타깃만 예외입니다. 타깃은 `rustup target add`로 사용자의 툴체인에 더합니다.
    - **찾는 순서**: PATH에 있고 버전이 맞으면 그것을 씁니다. 아니면 위 폴더에 있는 것을 씁니다. 둘 다 아닐 때만 설치합니다. PATH의 도구가 다른 버전이면 그대로 두고, 위 폴더에 맞는 버전을 설치합니다. 위 폴더에 이미 있는 도구는 `hyve build`, `hyve codegen`, `hyve test`도 씁니다.
    - **어느 명령이**: 설치는 `hyve dev`만 합니다. 다른 명령은 도구가 PATH에도 위 폴더에도 없으면 지금처럼 설치 명령을 알리고 오류로 끝냅니다.
    - **미리 빌드한 실행 파일 (제안, 2026-12-03)**: 패키지의 배포처가 이 기기에서 도는 실행 파일을 압축 파일로 내고, `hyve`의 소스가 그 압축 파일의 SHA-256을 가지고 있으면 내려받습니다. 체크섬은 내려받는 곳이 아니라 crates.io에 올라간 `hyve`에서 오므로, 배포처의 파일이 바뀌면 쓰지 않습니다. 지금은 `wasm-bindgen-cli` 0.2.130(템플릿이 고정하는 버전)뿐이고, wasm-bindgen 프로젝트가 GitHub 릴리스에 올리는 다섯 타깃입니다: macOS arm64·x86_64, Linux x86_64·arm64(정적 링크된 musl 빌드), Windows x86_64. `orbic-cli`·`serge-cli`는 미리 빌드한 파일이 아직 없어 컴파일합니다(결정 기록 #7).
      - 순서: `curl`로 HTTPS로만 받고, 압축을 풀기 전에 SHA-256을 확인하고, `tar`로 풀어 실행 파일만 `bin/`에 옮깁니다. 받은 프로그램이 실행되고 버전이 맞는지 확인합니다.
      - 실패하면: `curl`·`tar`가 없거나, 받지 못하거나, 체크섬이 다르거나, 받은 프로그램이 돌지 않으면 이유를 한 줄로 알리고 컴파일합니다. 받은 파일은 남기지 않습니다(남기면 같은 폴더로의 `cargo install`이 덮어쓰기를 거부합니다).
      - `hyve`가 체크섬을 모르는 버전과 타깃은 지금처럼 컴파일합니다. 템플릿이 고정하는 `wasm-bindgen` 버전을 올릴 때 다섯 타깃의 체크섬을 함께 더하고, 테스트가 이를 확인합니다.
    - **버전과 출처**: 워크스페이스 `Cargo.lock`의 버전을 설치합니다. 프레임워크가 crates.io가 아니라 경로나 git에서 오면 설치하지 않고 위 폴더도 보지 않습니다. 레지스트리의 같은 버전 번호가 그 소스와 같다는 보장이 없기 때문입니다.
    - **알림과 확인**: 설치하기 전에 무엇을 어느 폴더에 설치하는지 한 줄로 알리고, `cargo`의 출력을 그대로 보여 줍니다. 설치하는 `cargo`의 표준 입력은 비어 있습니다(`dev` 단계에 주는 파이프가 아닙니다). 설치가 끝나면 한 번 다시 확인합니다. 그래도 실행되지 않거나 버전이 다르면 설치한 폴더를 알리고 오류로 끝냅니다.
    - **단계 프로그램과의 약속**: `hyve`는 모든 단계에 환경 변수 `HYVE_TOOLS=<위 폴더의 절대 경로>`를 넘깁니다. 단계 프로그램은 자기가 쓰는 도구를 같은 순서로 찾습니다. 설치해도 되는 경우(`--no-install`이 없는 `hyve dev`)에만 `HYVE_TOOLS_INSTALL=1`을 함께 넘깁니다. 이 변수를 모르는 이전 버전의 단계 프로그램은 설치하지 않고 설치 명령을 알립니다. `wasm32-unknown-unknown` 타깃과 `wasm-bindgen-cli`는 `hyve-serge`가 맡습니다.
      - **`wasm-bindgen`을 먼저 (제안, 2026-12-03)**: `hyve-serge`는 페이지를 처음 빌드한 뒤에야 `wasm-bindgen`을 찾아서, 그 컴파일이 페이지 앞에 섰습니다(2026-12-03 벤치의 첫 실행에서 25.9초, 결정 기록 #7). 그래서 `hyve dev`가 단계를 띄우기 전에 `wasm-bindgen`을 위 폴더의 `wasm-bindgen-cli-<버전>/bin/`에 내려받아 둡니다. 웹 앱 멤버(`[package.metadata.serge] web = true`)가 있고, `--native`가 아니고, `Cargo.lock`에 처음 나오는 `wasm-bindgen`(`hyve-serge`가 읽는 것)이 crates.io에서 오고, PATH에도 폴더에도 그 버전이 없고, 위 "미리 빌드한 실행 파일"이 있을 때만입니다. `hyve`는 `wasm-bindgen`을 컴파일하지 않습니다. 내려받지 못하면 그렇다고 알리고, `hyve-serge`가 지금처럼 설치합니다. `hyve-serge` 0.1.2가 이미 그 폴더를 찾으므로 serge는 바뀌지 않습니다.
- **`codegen`**: Phase 1의 `hyve codegen`은 프레임워크 단계를 순서대로 실행하는 것이 전부이고, `hyve codegen --check`는 생성물이 현재 소스와 일치하는지만 확인해 다르면 실패합니다. Phase 1에서 단계를 제공하는 것은 `orbic`의 `sql!` 캐시입니다(`orbic/docs/01-dx-and-dsl.md` §4).

<a id="dev-reload"></a>

### 개발 리로드와 바이너리 핫패치 (확정, 2026-11-26)

| 단계 | 편집을 반영하는 방법 | 보존되는 상태 |
|---|---|---|
| Phase 1 · 현재 | `hyve-orbic dev`가 새 빌드의 서버를 띄우고 `hyve-serge dev`가 웹 페이지를 다시 로드합니다. | 로컬 DB에 기록한 값 |
| Phase 2 | 새 빌드 성공 후 기존 뷰가 명시적으로 등록한 상태를 내보내고, 새 뷰를 마운트해 복원합니다. 웹은 같은 탭의 개발 세션, 네이티브는 개발 감독 프로세스가 스냅샷을 잠시 보관합니다. | 워크스페이스·앱·뷰 인스턴스·상태 키와 모델/코덱 지문이 일치하고 검증에 통과한 값. 삭제·변경된 키는 초기값 |
| Phase 3 | `hyve dev --native`에서 `[serge] native_hotpatch = true`인 개발 빌드에 Subsecond 호출 지점을 생성합니다. 첫 지원 타깃은 `aarch64-apple-darwin`의 로컬 데스크톱 UI입니다. 다른 타깃·웹·백엔드는 Phase 2 경로를 씁니다. | 호스트가 소유한 상태. 패치 단위는 한 프레임이 끝나면 살아 있는 값이 없는 렌더 계산 함수 |

Phase 2에서 이전 `Signal<T>` 핸들, 소유자, 클로저, 네트워크 요청, 세션 자격 증명을 스냅샷에 넣지 않습니다. 새 뷰는 새 스코프 아래서 시그널과 구독을 만들고, 해제된 스코프의 작업은 취소합니다. 사용자의 변경 요청을 재생하지 않습니다. 빌드 실패 시 마지막 성공 빌드를 계속 사용하고, 스냅샷을 읽을 수 없으면 해당 키를 초기화한 이유를 개발 로그에 표시합니다. [시그널 아레나와 세대](../crates/hyve-state/src/runtime.rs) · [검증 디코더](../crates/hyve-serde/src/binary.rs)

Phase 3의 `hyve-serge` 개발 단계가 함께 검증한 동일 버전의 Dioxus 빌드 도구와 Subsecond 런타임을 사용합니다. 프레임워크가 생성한 캡처 없는 렌더 계산의 리터럴·연산만 바뀌었음을 생성 IR 비교로 판정합니다. 호출 서명·고정 크기 값 입출력·타깃·rustc·의존 잠금·피처가 모두 같아야 하며 외부 함수, TLS, 전역 상태, 비동기 작업, 소유 포인터를 이 경계에 허용하지 않습니다. 개발 도구 통신을 루프백으로 한정하고 현재 빌드 ID와 자식 PID가 일치하는 해당 세션의 산출물을 프레임 사이에서 적용합니다. 임의의 Rust 본문, 매크로, 모델·레이아웃·라우트·스키마의 변경과 호환성 판정 실패는 새 프로세스에서 복원합니다. 패치 적용 중 오류가 나면 해당 프로세스를 종료하고 마지막 정상 스냅샷과 성공 빌드로 재기동합니다. 릴리스 빌드에는 패치 도구·수신 경로를 링크하지 않습니다.

Subsecond 0.7.10은 함수 호출 경계를 제공하지만 구조체 레이아웃 변경과 패치 대상 크레이트의 스레드 로컬 상태에 제약이 있습니다. Rust ABI도 빌드 간 안정성을 보장하지 않습니다. 이 때문에 일반 컴포넌트 전체와 `hyve-state`를 패치 대상으로 삼을 수 없습니다. 구현 인수 시 같은 PID에서 렌더 상수 변경·상태 보존, 타입 변경 시 새 PID·해당 키 초기화, 빌드 실패 시 이전 화면 유지, 미지원 타깃의 재시작을 각각 확인합니다. [Subsecond의 제약과 지원 타깃](https://docs.rs/subsecond/0.7.10/subsecond/#struct-layout-and-alignment) · [Rust ABI](https://doc.rust-lang.org/reference/items/external-blocks.html#abi)

macOS arm64에서 `dx` 0.7.10을 PATH에 두거나 `HYVE_DX`로 지정합니다. 네이티브 앱 바이너리의 소스 파일 최상위에서 `#[::serge::render_value] fn width() -> u32 { 17 }`처럼 선언하면 해당 리터럴·산술식을 편집할 수 있습니다. 테스트는 CPU 창의 값이 17에서 29로 바뀔 때 PID와 카운터를 확인합니다. 컴파일 실패 후 기존 창이 응답하는지, 일반 편집 후 새 창에서 카운터가 복원되는지, 타입 변경 후 초기값을 쓰는지도 검사합니다. [네이티브 개발 창 인수 테스트](https://github.com/hyperish/serge/blob/main/apps/serge-cli/tests/hotpatch.py)

## 3. 진단 메시지 원칙

- 에러 메시지는 항상 **(1) 무엇이 잘못되었는지, (2) 어느 매크로/스팬에서 발생했는지, (3) 어떻게 고쳐야 하는지(예시 코드 포함)** 세 가지를 함께 출력합니다.
- `cargo expand` 또는 `hyve lint --expand`로 proc macro가 생성한 순수 Rust 코드를 언제든 투명하게 확인할 수 있어야 합니다.
