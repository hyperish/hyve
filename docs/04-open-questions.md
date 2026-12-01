# 04. 결정 기록 (hyve)

> 기준일 2026-12-02 · 결정은 **확정**이며, 이전 기록의 제안과 구현 상태는 각 항목에 표시합니다.

`hyve`의 설계 결정과 그 근거를 추적합니다.

## 열려 있는 결정

- **#4 · `hyve dev`가 도구를 설치하는 방식의 세부** (제안, 2026-12-02). #3에서 정해진 것은 `hyve dev`가 없는 도구 넷을 직접 설치하고 끄는 옵션을 둔다는 것까지입니다. 아래는 그 선택지에 없던 내용이라 제안이고, 0.1.2는 이 제안대로 냅니다. [없는 도구의 설치](01-dx-and-dsl.md)
  - 설치하는 곳은 PATH가 아니라 `hyve`만 쓰는 폴더(`<CARGO_HOME>/hyve-tools`)입니다. 사용자가 설치해 둔 다른 버전의 도구를 바꾸지 않기 위해서입니다. 대안은 안내하던 명령 그대로 `~/.cargo/bin`에 설치하는 것입니다. 그러면 `cargo install --list`에 보이지만, 버전이 다른 도구가 이미 있을 때 그것을 바꾸게 됩니다.
  - 설치는 `hyve dev`만 합니다. `hyve build`, `hyve codegen`, `hyve test`는 이미 설치된 것을 쓰기만 합니다.
  - 프레임워크가 crates.io에서 올 때만 설치합니다.
  - Rust 타깃은 `rustup target add`로 사용자의 툴체인에 더합니다. `rustup`이 없으면 설치 명령을 알립니다.

- **#6 · `init`의 질문과 출력의 세부** (제안, 2026-12-02). #5에서 사용자가 정한 것 밖의 내용입니다. [`init`이 묻는다 · 터미널 출력](01-dx-and-dsl.md)
  - 질문은 셋(이름, 무엇을 만드는가, UI가 도는 곳)이고 기본값은 풀스택 앱과 웹입니다. 풀스택을 기본으로 둔 것은 제품의 주된 길이기 때문이고, 대안은 UI 앱을 기본으로 두는 것입니다.
  - 터미널이 아니면 묻지 않고 기본값으로 만듭니다. 대안은 `--template` 없이는 실패하게 하는 것입니다. 그러면 문서의 `hyve init notes-app` 한 줄이 스크립트에서 동작하지 않습니다.
  - 옵션 이름은 `--platforms`와 `--yes`이고, 템플릿 이름 셋은 그대로 둡니다.
  - 옵션 없는 `hyve dev`가 무엇을 띄울지는 `[package.metadata.serge]`의 `web`과 `desktop`이 정합니다. `desktop`은 새 키입니다.
  - 프롬프트는 `console` 크레이트 위에 직접 그립니다. 대안은 `dialoguer`·`cliclack` 같은 프롬프트 라이브러리입니다.
  - `hyve dev`는 터미널에서 단계들의 출력을 받아 다시 그립니다. Cargo의 진행 줄은 맨 아래 한 줄로 줄이고 나머지 줄은 단계 이름을 붙여 그대로 보여 줍니다. 대안은 단계가 상태를 기계가 읽는 형식으로 알리게 하는 것으로, 그러면 "서버·페이지 준비됨"을 표로 보여 줄 수 있지만 세 레포의 약속이 하나 늘어납니다. `--verbose`는 예전처럼 그대로 흘립니다.
- **#7 · 첫 `hyve dev`가 몇 분 걸리는 것** (미정, 2026-12-02). 사용자가 "hyve init, hyve dev하면 바로 되어야지"라고 했는데, 처음 한 번은 도구 셋(`orbic-cli`, `serge-cli`, `wasm-bindgen-cli`)을 소스에서 컴파일하느라 호스티드 Linux 러너에서 382초가 걸렸습니다. 화면을 읽기 좋게 만드는 것으로는 이 시간이 줄지 않습니다. 줄이려면 미리 빌드한 실행 파일을 내려받게 해야 하고, 그러려면 플랫폼별 바이너리를 만들어 올리는 배포 절차와 내려받은 파일을 검증하는 방법을 정해야 합니다. 사용자의 결정이 필요합니다.

## 결정됨

- **#5 · `hyve init`이 무엇을 만들지 묻고, 출력은 색과 배치로 읽히게** (2026-12-02, 확정). 0.1.2를 써 본 사용자가 "hyve init했을때 뭔 에러난줄 알았네.. 터미널 메시지 이쁘게 컬러링도하고 레이아웃도 하고 안하냐? 그리고 hyve init, hyve dev하면 바로 되어야지;; 심지어 내가 web플젝인지, 서버인지도 모르는데 냅다 ios빌드랑 server 코드가 들어가있는데? 적어도 vite create처럼 시작할때 repl로 묻기라도 하든가;; cli 사용성 vite나 yay의 반이라도 따라가봐라;"라고 정했습니다. 확정된 것은 네 가지입니다. 시작할 때 묻는다, 고르지 않은 것(iOS, 서버)을 넣지 않는다, `hyve init` 다음 `hyve dev`가 그대로 동작한다, 출력에 색과 배치를 쓴다. 질문의 내용과 기본값, 옵션 이름, 그리는 방법은 #6의 제안입니다. [`init`이 묻는다 · 터미널 출력](01-dx-and-dsl.md)
- **#3 · `hyve dev`가 없는 도구를 직접 설치** (2026-12-02, 확정). 0.1.2를 어떻게 낼지 물었을 때 사용자가 "hyve dev까지 고친 뒤 배포"를 골랐습니다. 그 선택지의 설명은 "`hyve dev`가 없는 도구(orbic-cli, serge-cli, wasm32 타깃, wasm-bindgen-cli)를 직접 설치하게 고친 다음 세 레포를 0.1.2로 배포합니다. 배포가 그만큼 늦어지고, hyve가 사용자 기기에 프로그램을 설치하게 됩니다(끄는 옵션을 둡니다)."였습니다. 그 전까지 `hyve dev`는 도구가 없으면 설치 명령을 알리고 멈췄고, 풀스택 앱을 처음 띄우려면 명령 넷을 따로 실행해야 했습니다. 설치하는 폴더와 찾는 순서 같은 세부는 #4의 제안입니다. [없는 도구의 설치](01-dx-and-dsl.md)
- **`cargo install hyve`가 `hyve` 명령을 설치** (2026-12-01, 확정). 사용자가 "hyve cli는 cargo install hyve하면 바로 hyve init이 되어야하는거 아니냐?"라고 정했습니다. 2026-11-19에 패키지명·크레이트명·CLI명을 `hyve`로 일치시킨다고 확정했는데, 구현이 실행 파일을 `hyve-cli` 패키지에 두어 `cargo install hyve`가 실패했습니다. `hyve` 패키지가 실행 파일을 갖게 하는 방식과 `default-features = false` 규칙은 제안입니다. [설치](01-dx-and-dsl.md), [크레이트 구조](02-architecture.md)
- **공유 시그널의 중첩 대여** (2026-11-30, 0.1.1의 제안대로 결정). 다른 스레드가 쥔 값은 기다리고, 같은 스레드의 재대여와 반대 순서 대여로 멈추는 경우에만 실패합니다. [중첩 대여](02-architecture.md)
- **#1 · 개발 중 바이너리 핫패칭** (2026-11-26). Phase 2는 선언한 값의 스냅샷을 새 인스턴스에 복원합니다. Phase 3는 네이티브 UI의 제한된 렌더 함수에만 Subsecond를 옵트인합니다. 적용 범위를 입증할 수 없는 편집은 재시작합니다. [적용 조건과 복구](01-dx-and-dsl.md#dev-reload)
- **검증 문법** (2026-11-26). 본문에서 Phase 2로 결정을 미뤘던 `pattern`과 모델 불변조건의 선언, 오류와 스키마 표현을 정했습니다. [검증 규칙](02-architecture.md#validation-rules)

- **Rust/Cargo 대비 Bun 포지셔닝 확정** (2026-11-17): 초기화·로컬 개발·린트·테스트·빌드를 제공하는 올인원 CLI와 기본 내장 범용 코어 모듈(`00-overview.md`)
- **`hyve-state` 반응성 코어의 `signal(0)` 표기 및 단일 `Copy` 아레나 핸들(`Signal<T>`, `!Send`만 `LocalSignal<T>` 옵트인) 확정** (2026-11-17 ~ 2026-11-19): `02-architecture.md` §2.2
- **웹 전용 OpenAPI 제외, UI 선언적 DSL(`ui!`) 제외 및 범용 스키마·검증(`hyve-validate`)·인터페이스(`hyve-api`) 경계 확정** (2026-11-18): `00-overview.md`, `02-architecture.md`
- **crates.io 비충돌 고유명 `hyve`(구 `hyper`) 및 순수 `MIT` 라이선스 확정** (2026-11-19): 레포명·crates.io 패키지명·Rust 크레이트명·CLI명을 `hyve`로 1:1 일치
- **MIT 포크 스택(`rkyv`·`reactive_graph`·`winnow`·`ariadne`·`ulid`·`bytemuck`·`rtrb`/`crossbeam-queue`), `reactive_graph` SoA 내부 개조 방향 및 Phase 1~3 우선순위 컷 확정** (2026-11-19):
  - Phase 1(`v0.1.0`): `hyve-core`·`hyve-state`·`hyve-serde`(`rkyv`+JSON)·`hyve-validate`·`hyve-macros`(`#[model]`·`#[validate]`·`#[hyve::test]`·`#[server]`)·`hyve-api`·`hyve-parser`·`hyve-diagnostics`·`hyve-config`·`hyve-cli`(`init`·`dev` 기본 실행·`test`·`build` 기본)
  - Phase 2(`v0.2.0`): `hyve dev` 상태 보존 HMR·`hyve lint`·`asset!`·`hyve-trace`·`SharedRingBuf` OS `shm` IPC
  - Phase 3(`v0.3.0+`): 바이너리 핫패칭·스토어 패키징·코드 사이닝·델타 업데이터 (`02-architecture.md` §3)
- **Phase 1 의존 폐포 보정** (2026-11-24): `orbic`·`serge`의 Phase 1이 필요로 하는 `hyve-macros`·`hyve-api`와 매크로의 빌드 의존성인 `hyve-parser`·`hyve-diagnostics`를 Phase 1에 포함(위 목록에 반영). `serge` Phase 1의 `serge-web-dev`가 붙을 수 있도록 `hyve dev`의 기본 실행(HMR 없는 실행·재시작)도 Phase 1에 두고, 상태 보존 HMR은 Phase 2 유지. `asset!`는 Phase 2 유지
- **`#[server]` 매크로 소유와 해석 경계 확정** (2026-11-24): `#[server]`/`#[server_ctx]`는 `hyve-macros`가 소유. 메서드·경로 인자는 `hyve`가 해석하지 않는 바인딩 메타데이터이며 `orbic`만 HTTP 라우트로 해석 (`02-architecture.md` §1, §2.4, `03-adapters-and-pipeline.md` §2)
- **포크 표 보정** (2026-11-24): `slotmap`(`Zlib` 단독)은 포크 대상에서 제외하고 아레나 설계 레퍼런스로만 사용(아레나는 자체 구현). `rtrb` 라이선스 기재, 표의 버전은 확인 시점 스냅샷으로 취급 (`02-architecture.md` §3)
- **수명·호환·의존 규칙 추가(제안)** (2026-11-24): `Ctx<T>`와 시그널의 스코프 수명, 고속 레일의 스키마 일치 규칙, `hyve-parser`·`hyve-diagnostics`의 의존 방향을 `02-architecture.md` §2.1~§2.3에 **제안**으로 추가
- **`#[server]` 호출 스텁의 인자·오류 전달 규칙 확정** (2026-11-24): 전송 인자는 0개면 빈 요청, 1개면 그 값 자체, 2개 이상이면 선언 순서대로 하나의 요청 모델로 묶음. `Valid<T>`는 스텁에서 `T`로 받고 서버가 항상 재검증. 오류는 종류·`code`·`details`·재시도 가능 여부·`requestId`를 두 레일에서 똑같이 복원하며, 고속 레일에도 내부 세부 비노출을 적용 (`02-architecture.md` §2.4). 범위 밖으로 남긴 것: 본문 없는 메서드 바인딩의 표준 레일 매핑, 전송 실패 코드 이름, 클라이언트 사전 검증, 자동 멱등 키 — 구현 단계에서 **제안**으로 다룸
- **오류 값의 필드 구성 확정** (2026-11-24): 종류·`code`·`message`·`details`·재시도 가능 여부·`requestId`. 상태 코드 대응은 어댑터가 가짐 (`02-architecture.md` §2.1)
- **비동기 런타임과 외부 의존성 확정** (2026-11-24): 코어 크레이트는 런타임 비의존, 네이티브 런타임은 `tokio`(외부 의존성), `#[hyve::test]`는 `tokio` 현재 스레드 런타임으로 실행. proc macro의 `syn`·`quote`·`proc-macro2` 사용은 **제안** (`02-architecture.md` §2.5, §3)
- **구현 전 세부 규칙 추가(제안)** (2026-11-24): 설정 우선순위와 환경 변수 이름, CLI 공통 계약, `Ulid` 난수부와 단조 증가, 취소 관찰 방식, `Memo<T>` 읽기 전용과 이펙트 1회 실행, JSON 어댑터의 입력 한도, 스키마 지문 전달, 스텁의 전송 실패 코드·사전 검증·재시도 없음 (`01-dx-and-dsl.md` §1, §2, `02-architecture.md` §2.1~§2.4)
- **Phase 1 구현 계획 문서 추가** (2026-11-24): 작업 순서와 완료 기준을 `05-implementation-plan.md`에 둠
- **`#[server]` 스텁을 모든 빌드에 둠** (2026-11-24): 함수 이름으로 부르는 것은 서버 빌드에서도 스텁이며, 핸들러 본문에는 `orbic`의 등록을 거친 요청 파이프라인으로만 닿음. 포트 없는 풀스택 테스트가 성립하도록 2026-11-24의 스텁 계약을 넓힘 (`02-architecture.md` §2.4)
- **인라인 서버 함수 전송 계약 추가(제안)** (2026-11-24): 매크로가 남기는 것, 스텁의 전송 조회, 고속 레일의 HTTP 운반 형식과 불일치 폴백, 표준 레일의 오류 복원, 자격 증명의 책임을 한 절에 모음. 미디어 타입과 헤더 이름은 `hyve-api` 상수가 기준 (`03-adapters-and-pipeline.md` §3)
- **경계 세부 추가(제안)** (2026-11-24): `rkyv` 포맷 제어 조합(`little_endian`·`aligned`·`pointer_width_32`), JSON의 손실 없는 표현(JSON 수로 정확히 표현할 수 없는 정수와 비유한 부동소수는 문자열), `#[server]`·`#[validate]`의 Phase 1 문법, 스키마 메타데이터의 소유(`hyve-validate`), `Id<T>`·`HyveError`·`Path<T>`·`Query<T>`의 소유, `#[hyve::test]` 런타임의 위치(`hyve`의 `test` 피처), `hyve.toml` 구조와 환경 변수 접두어, CLI의 템플릿·옵션 이름과 프레임워크 단계 호출 방식 (`01-dx-and-dsl.md` §1, §2, `02-architecture.md` §1, §2)
- **전송 트레이트의 수준과 폴백 조건 정리(제안)** (2026-11-24): 전송 트레이트는 타입이 있는 호출 수준이고 레일 선택·HTTP 변환·폴백은 전송 구현의 일. 고속 레일 요청에 `415`가 오면 `code`와 무관하게 표준 레일로 한 번 폴백. 인프로세스 전송은 기본적으로 직렬화하지 않음. `Page<T>`·`CursorParams`를 `hyve-api` 소유로 옮김. `hyve`가 프레임워크 실행 파일에 제공 단계를 묻는 절차 추가 (`01-dx-and-dsl.md` §2, `02-architecture.md` §2.4, `03-adapters-and-pipeline.md` §3)
- **포크 착수 방식 적용** (2026-11-24): `rkyv`·`winnow`·`ariadne`·`bytemuck`은 정확한 버전 고정 의존, `hyve-state`와 `Ulid`·`SharedRingBuf`는 레퍼런스를 둔 자체 구현, JSON은 `serde_json` 대신 `#[model]`이 생성하는 자체 코덱. 확정된 포크 스택의 실행 방식을 바꾼 것 (`02-architecture.md` §3)
- **`#[model]` 입력 범위와 시그널 표면 확정(제안)** (2026-11-24, 미정 #2 해소): `#[model]`은 이름 있는 필드의 구조체(제네릭 포함)와 단위 배리언트만 가진 enum을 받고, 그 밖은 컴파일 타임 진단. enum의 JSON 값은 배리언트 이름의 `snake_case` 문자열. 소유하지 않은 속성(`#[table]`, `#[pk]` 등)은 그대로 통과. `Signal<T>`·`Memo<T>`는 `T: Clone`일 때 `sig()`로 읽을 수 있고(호출식이 `Deref` 대상 `dyn Fn() -> T`로 자동 역참조되는 것을 이용), `Signal<T>`는 `+=` 같은 복합 대입과 `Signal<bool>::toggle()`을 제공. `SharedRingBuf<T>`는 `T: bytemuck::Pod`인 덮어쓰기 링이며 `read_latest_snapshot(&mut [T]) -> usize`로 최신 샘플을 찢어짐 없이 복사 (`02-architecture.md` §2.1, §2.2)
- **구현 중 보정(제안)** (2026-11-24, Phase 1 1~7단계): `rkyv` 고수준 API가 깊이 한도 없이 검증해 작은 악성 아카이브로 스택이 넘칠 수 있어 깊이 128 한도를 둔 검증기 사용. `usize`/`isize`는 와이어 타입에서 제외(바이너리 32비트와 JSON·스키마 64비트가 어긋남). 스키마 없는 `Value`는 JSON에서도 정수 정확·부동소수 표기를 유지해 두 레일의 오류 `details`가 같음. 제네릭 모델의 스키마 이름은 타입 인자를 붙임(`Page_Project`). 직접 재귀 모델 지원, 상호 재귀는 미지원. `hyve`를 재수출하는 프레임워크를 위한 매크로의 `crate = <경로>` 인자. 7단계를 6단계보다 먼저 진행 (`02-architecture.md` §2.3·§2.4, `05-implementation-plan.md` §2)
- **설정 로더 세부(제안)** (2026-11-24, Phase 1 8단계): 원천은 최상위 필드 단위로 덮음, `hyve.toml`은 가장 가까운 상위 디렉터리에서 찾음, 환경 변수·`--set`의 비문자열 값은 TOML 값 문법, 접두어만 맞는 환경 변수는 무시, 프레임워크 테이블의 환경 변수 접두어는 `HYPERISH_<테이블>`, `hyve.toml`은 TOML 1.0 부분집합. 모델 기본값은 제네릭이 아닌 `#[model]`이 `Default` 구현 여부를 알려 주는 방식으로 읽음 (`01-dx-and-dsl.md` §1). 문서 예시 테스트와 코어 경계 검사는 픽스처 크레이트 `hyve-tests`에 둠 (`05-implementation-plan.md` §2)
