# hyperish/hyve

하이퍼리쉬(Hyperish) 제품군과 프레임워크 패밀리(`orbic`, `serge`) 전체를 아우르는 **올인원(All-in-One) 코어 개발 프레임워크 및 툴체인** 레포입니다.

> **상태: 0.x 프리뷰입니다.** API와 CLI는 릴리스마다 바뀔 수 있고, 지금까지는 패치 버전(0.1.x)에서도 호환을 깨는 변경이 있었습니다. `hyve`·`orbic`·`serge`는 한 버전으로 함께 릴리스하고 서로를 정확한 버전(예: `=0.1.4`)으로 고정하므로, 셋을 함께 올립니다. 바뀐 점은 [CHANGELOG.md](CHANGELOG.md)에, 보안 문제를 비공개로 알리는 방법과 지원 버전은 [SECURITY.md](SECURITY.md)에 있습니다.

> **포지셔닝: 기존 Rust / Cargo 생태계가 Node.js라면, `hyve`는 Bun입니다.**

이 비유는 프로젝트 생성부터 개발 서버·테스트·빌드까지 도구 하나로 한다는 뜻이고, 속도 비교가 아닙니다. bun과 직접 잰 결과는 [`apps/hyve-stack-bench`](apps/hyve-stack-bench)에 있습니다.

## 시작하기

```sh
cargo install hyve      # 실행 파일 `hyve`를 설치합니다
hyve new                # 이름, 무엇을 만들지, UI가 도는 곳을 묻습니다
cd my-app
hyve dev                # 고른 것을 띄웁니다. 저장하면 다시 빌드합니다
```

- `hyve new`는 새 폴더에, `hyve init`은 지금 폴더에 만듭니다(`cargo new`·`cargo init`과 같습니다). `hyve create`는 `hyve new`와 같습니다. `hyve new`·`hyve create`는 0.1.4 다음 릴리스부터 있습니다. 지금 crates.io의 0.1.4에서는 `hyve init`이 터미널에서 이름을 묻고 새 폴더를 만드니, 위의 `hyve new` 대신 `hyve init`을 칩니다.
- 무엇을 만들지는 0.1.3부터 묻습니다. 고르지 않은 것(서버, 데스크톱, iOS, Android)의 파일과 설정은 쓰지 않습니다. 스크립트에서는 옵션으로 같은 답을 줍니다: `hyve new notes-app --template fullstack --platforms web,desktop`. 터미널이 아닌 곳에서 옵션을 주지 않으면 기본값(풀스택 앱, 웹)으로 만들고 그렇게 했다고 알립니다. 이때 `hyve new`에는 폴더 이름이 필요하고(`hyve new notes-app`), `hyve init`은 지금 폴더에 만듭니다. `hyve new --help`에 선택지가 있습니다.

- `cargo install hyve`는 0.1.2부터 됩니다. 0.1.1은 실행 파일이 `hyve-cli` 패키지에 있어서 `cargo install hyve-cli`로 설치합니다. 그렇게 설치해 둔 곳에서는 `cargo uninstall hyve-cli`를 먼저 실행합니다.
- `hyve dev`는 프레임워크의 도구(`hyve-orbic`, `hyve-serge`)를 부릅니다. 0.1.2부터는 처음 실행할 때 없는 도구를 직접 설치합니다. 대상은 `orbic-cli`, `serge-cli`, 그리고 웹 빌드에 필요한 Rust 타깃 `wasm32-unknown-unknown`과 `wasm-bindgen-cli`입니다. `orbic-cli`와 `serge-cli`는 `hyve` 0.1.4부터, 프로젝트가 쓰는 버전이 0.1.4 이상이고 그 버전의 GitHub 릴리스에 이 기기용 미리 빌드한 파일이 있으면 내려받습니다. 압축 파일은 hyperish 릴리스 키로 서명된 `SHA256SUMS`로 확인한 뒤에 풉니다. 그 버전이 0.1.3까지이거나 프리릴리스이거나 이 기기용 파일이 없으면 소스에서 컴파일하므로 그 실행은 오래 걸립니다(0.1.2 릴리스 노트의 측정: 아무것도 설치되지 않은 GitHub 호스트 Linux 러너에서 382초, 의존성을 이미 빌드해 둔 최근 Mac에서 약 1분). 받지 못하거나(릴리스에 파일이 아직 붙지 않았을 때 포함) 서명이나 체크섬이 맞지 않을 때도 한 번 알리고 컴파일합니다. `wasm-bindgen-cli`는 `hyve`가 SHA-256을 가진 미리 빌드한 파일이 이 기기용으로 있으면 내려받고, 없으면 컴파일합니다. 설치 위치는 Cargo 홈(`~/.cargo`)의 `hyve-tools`이고 PATH에는 두지 않습니다. 직접 설치해 둔 도구는 바꾸지 않습니다. `hyve dev --no-install`은 설치하지 않고 무엇이 없는지 알립니다. 생성된 프로젝트의 README에 직접 설치하는 명령이 있습니다.
- 기존 크레이트에서 라이브러리로만 쓸 때는 `cargo add hyve --no-default-features`로 추가합니다. 기본 피처 `cli`는 위 실행 파일을 위한 것이라, 켜 두면 명령의 의존성까지 컴파일합니다.

```rust
use hyve::prelude::*;

// 웹·서버뿐 아니라 그래픽 엔진, 네이티브 앱, CLI, 설정·에셋 포맷 등 모든 범용 개발에서
// 모델 하나만 선언하면:
// 1) 고성능 직렬화/역직렬화 (hyve-serde)
// 2) 구조적 데이터 검증 (hyve-validate)
// 3) 범용 스키마 메타데이터(hyve-validate)와 스키마 지문(hyve-serde)
// 가 한 번에 도출됩니다. `#[server]` 함수(hyve-api)는 이 모델을
// 인자와 결과로 그대로 주고받습니다.
#[model]
pub struct SceneConfig {
    #[validate(len = 1..=80)]
    pub name: String,
    #[validate(range = 1..=240)]
    pub target_fps: u32,
}
```

## 왜 `hyve`인가?

| 기존 Rust 생태계의 한계 | `hyve`의 해답 |
|---|---|
| **크레이트 조립 지옥**: 새 프로젝트마다 `serde`, 파서, 시그널, 검증기, 에러, 스키마 리플렉션 등 수십 개 크레이트를 직접 고르고 호환성을 맞춰야 함 | **기본 내장(Batteries-included) 범용 코어**: 반응형 상태(`signal`), 직렬화, 파서, Validation, 범용 스키마·규격 인터페이스가 단일 코어로 내장 |
| **파편화된 빌드·개발 도구**: `cargo-watch`, 번들러, `nextest`, 린트 러너를 따로 설치·설정해야 함 | **올인원 CLI**: `hyve new` → `hyve dev` → `hyve test` → `hyve lint` → `hyve build` 하나로 범용 크레이트·엔진·백엔드(`orbic`)·UI(`serge`)를 모두 구동(프레임워크 도구 `hyve-orbic`·`hyve-serge`는 첫 `hyve dev`가 직접 설치) |
| **구조를 강제하는 프레임워크**: 고정된 폴더 구조나 매크로 감옥에 갇혀 대형 프로젝트에서 아키텍처 고점이 막힘 | **아키텍처를 제한하지 않는 고점(High-Ceiling)**: 빠른 시작용 매크로와 저수준 순수 Rust 빌더·코어 프리미티브를 1:1로 열어 개발자가 직접 아키텍처를 설계 |

상위 범용 명세와 문서 상태 규칙(`확정` / `제안` / `미정`)은 [`hyperish/docs`](https://github.com/hyperish/docs)를 따릅니다.

## 문서 목록

| 번호 | 문서 | 내용 |
|---|---|---|
| 00 | [개요와 범위](docs/00-overview.md) | `hyve`의 정체성, 책임 경계, 레퍼런스, 코어 `ref` 수직화 원칙 |
| 01 | [DX 및 코어 매크로·CLI 설계](docs/01-dx-and-dsl.md) | 범용 모델·검증·설정·상태 DX 및 `new`/`init`/`dev`/`lint`/`test`/`build` 올인원 CLI |
| 02 | [아키텍처와 크레이트 구조](docs/02-architecture.md) | `apps/`, `crates/` 모노레포 구성, 상태성·직렬화·파서·규격 인터페이스 코어 |
| 03 | [파이프라인과 호환 어댑터](docs/03-adapters-and-pipeline.md) | `orbic`·`serge` 타깃 연결 파이프라인, 규격 통합 인터페이스, 외부 호환 어댑터 |
| 04 | [결정 기록](docs/04-open-questions.md) | `hyve` 레포의 열린 항목과 확정된 계약 |
| 05 | [구현 계획](docs/05-implementation-plan.md) | Phase 1 작업 순서와 완료 기준 |
