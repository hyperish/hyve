# 02. 아키텍처와 크레이트 구조 (hyve)

> 워크스페이스 구조, 코어의 기준 역할과 검증 문법은 **확정**입니다. 기존 크레이트 분할 제안은 각 절에 표시합니다. 기준일 2026-11-26

`hyve` 레포는 Cargo 워크스페이스 기반의 모노레포(`apps/`, `crates/`)로 구성합니다(`hyperish/docs`의 `05-development-rules.md` §1).

## 1. 워크스페이스 디렉터리 구조 (제안)

```
hyve/
  apps/
    hyve-cli/          # `hyve` 명령의 구현 라이브러리 (대표 명령: init, dev, lint, test, build + 보조 codegen — 01-dx-and-dsl.md §2 참조)
  crates/
    hyve/              # 사용자 진입 크레이트 (단일 의존성 재수출 + prelude)와 실행 파일 `hyve` (`cli` 피처)
    hyve-core/         # 수명, 소유권, 오류, 취소 토큰, 기본 타입(Ulid, Timestamp), Lock-Free/Shm 공용 Ring Buffer(`SharedRingBuf`), Ctx<T>
    hyve-macros/       # 범용 코어 proc macro (`#[model]`, `#[validate]`, `#[hyve::test]`, `#[server]`/`#[server_ctx]`, `asset!`, proc-macro = true)
    hyve-state/        # 범용 반응형 상태(`signal(init)`, memo, effect, store) 및 스냅샷 모델
    hyve-serde/        # 고성능 내부 직렬화·역직렬화 코어 + 포맷 어댑터 트레이트
    hyve-validate/     # 범용 데이터 검증(`#[validate]`, `Valid<T>`) 및 타입/제약 스키마 메타데이터
    hyve-config/       # `.env`, `hyve.toml`, 환경 변수, CLI 인자 통합 로더 (시작 시점 `hyve-validate` 자동 검증)
    hyve-trace/        # 전 계층 통합 구조화 로깅·트레이싱·메트릭 (`TraceId`/`RequestId` 전파)
    hyve-parser/       # DSL·스키마·포맷용 고성능 파서 콤비네이터/토크나이저 코어
    hyve-api/          # 범용 규격 인터페이스(Contract), 인라인 서버 함수 계약, 추상 테스트 클라이언트 트레이트
    hyve-diagnostics/  # 컴파일 타임·런타임 구조화 진단 및 에러 리포팅
```

- 외부 개발자와 상위 레이어(`orbic`, `serge` 및 개별 제품)는 기본적으로 진입 크레이트(`hyve`) 또는 명시된 코어 크레이트(`hyve-core`, `hyve-state`, `hyve-serde`, `hyve-validate`, `hyve-config`, `hyve-trace`, `hyve-api`)를 참조(`ref`)합니다.
- 포크 소스는 그것을 쓰는 크레이트 안의 모듈로 편입하는 것을 기본으로 하고(`hyperish/docs` `05-development-rules.md` §7), 외부에는 `hyve-*`의 안정 인터페이스만 노출합니다.
- 타입·제약 스키마 메타데이터는 `hyve-validate`가 정의하고, `hyve-api`의 계약 디스크립터는 이를 참조만 합니다. 그래서 `hyve-api`는 `hyve-validate`에 의존합니다.
- 실행 파일 `hyve`는 `hyve` 패키지가 제공합니다(확정, 2026-12-01: `cargo install hyve` → `hyve init`). 패키지 이름, 크레이트 이름, 명령 이름이 모두 `hyve`입니다. 명령의 구현은 `apps/hyve-cli`의 라이브러리에 있고 `hyve`의 `cli` 피처(기본으로 켜짐)가 그것에 의존합니다. `hyve`를 라이브러리로 쓰는 쪽은 `default-features = false`로 명령의 의존성을 뺍니다([설치](01-dx-and-dsl.md)). 0.1.1까지는 실행 파일이 `hyve-cli` 패키지에 있었습니다.
- 코어 크레이트는 `hyve`(진입 크레이트)에 의존하지 않습니다. `hyve`가 선택 의존성으로 명령과 테스트 런타임을 끌어오기 때문입니다. [경계 테스트](../crates/hyve-tests/tests/boundary.rs)가 이 선택 의존성이 보이는지 확인합니다.

## 2. 코어 모듈별 책임 (제안)

### 2.1 `hyve-core` (기반 계약 · 공용 Ring Buffer · 컴포넌트 컨텍스트)
- 식별자(ID), 시각, 상관관계 ID(`RequestId`/`TraceId`), 구조화된 오류 분류(`Domain` / `Infra` / `Internal`), 구조적 취소(`CancellationToken`), 컴포넌트 컨텍스트(`Ctx<T>`) 계약을 제공합니다. `Ctx<T>`는 주입된 값의 스코프(앱·컴포넌트·요청) 동안만 유효한 대여 핸들이며, 요청 스코프 값은 요청이 끝나면 해제됩니다.
- **오류 값 (확정, 2026-11-24)**: 구조화 오류(`HyveError`, `HyveResult<T>`는 이를 오류로 갖는 별칭)는 종류(`Domain`/`Infra`/`Internal`), 안정된 `code`(snake_case), 사람용 `message`, 구조화된 `details`, 재시도 가능 여부, 상관관계 ID(`requestId`)를 가집니다. 호출자는 `code`로 분기하고 `message`는 해석하지 않습니다. 외부 규약의 상태 코드 대응은 이 타입이 아니라 어댑터가 가집니다(`03-adapters-and-pipeline.md` §2). 이 필드 구성은 `#[server]` 호출 스텁 계약(§2.4)의 전제입니다.
- **식별자**: `Id<T>`는 대상 타입으로 구분되는 `Ulid` 래퍼이며 `Id::new()`로 새 값을 만듭니다. `Ulid`는 ULID 규격(48비트 밀리초 타임스탬프 + 80비트 난수)을 따르고, 난수부는 암호학적 난수원에서 채웁니다(ULID 규격, 2026-11-24 확인: https://github.com/ulid/spec). 그래도 ID는 식별용이며 세션·토큰 같은 자격 증명으로 쓰지 않습니다(`hyperish/docs` `02-core-contracts.md` §6). 규격상 같은 밀리초 안의 정렬 순서는 보장되지 않으므로, 한 프로세스 안에서는 규격의 단조 증가 방식을 적용합니다(제안).
- **스코프**: 스코프를 만들고, 값을 제공하고, 해제하는 API는 `hyve-core`의 공개 인터페이스이며 `orbic`(앱·컴포넌트·요청)과 `serge`(앱·기능·뷰)가 이를 호출해 `Ctx<T>`를 채웁니다. 조립 규칙 자체는 각 레포가 가집니다(제안).
- **취소**: `CancellationToken`은 부모의 취소가 자식에게 전파되는 트리이며, 폴링과 대기(`await`) 양쪽으로 관찰할 수 있습니다(제안).
- `SharedRingBuf<T>`(`T: bytemuck::Pod`)는 최신 샘플을 덮어쓰는 링이며, 읽는 쪽은 `read_latest_snapshot(&mut [T]) -> usize`로 가장 최근 샘플부터 채울 수 있는 만큼 찢어짐 없이 복사합니다. 핸들은 복제해 여러 곳에서 읽을 수 있습니다(제안, 2026-11-24).
- 인프로세스 스레드 간 및 로컬 멀티프로세스 공유 메모리(`shm`/`mmap`) 간에 대용량·120fps 실시간 스트림을 락·복사 없이 주고받는 **Lock-Free SPSC/MPMC 공용 링 버퍼(`SharedRingBuf<T>`)** 프리미티브를 제공합니다. OS 공유 메모리(`shm`) 모드는 Rust 메모리 안전성(`unsafe` 근거 주석 필수)을 위해 다음 계약을 강제합니다:
  - **레이아웃 제약**: `#[repr(C)]` 고정 크기 POD(`Pod + Zeroable`) 타입 또는 검증된 바이트 프레이밍 전용이며, 힙 포인터(`String`, `Vec` 등)나 레이아웃 미보장 타입의 직접 배치를 컴파일 타임에 금지합니다.
  - **찢어짐(Tearing) 방지**: Producer가 고속으로 덮어쓰는 환경에서 불안정한 원시 슬라이스 대여를 허용하지 않고, 스냅샷 복사(seqlock/더블·트리플 버퍼) 또는 명시적 읽기 가드(`ReadGuard`) 모델을 강제합니다.
  - **수명·권한·샌드박스**: 프로세스 비정상 종료 시 잔여 `shm` 객체 정리 규칙, 타 사용자 접근 차단(`0600` 권한 격리), macOS App Sandbox / iOS App Group 컨테이너 경계를 준수합니다.

### 2.2 `hyve-state` (상태성 / Reactivity — `signal()` & 단일 `Copy` 아레나 핸들 확정)
- React 훅 모방(`use_signal(|| 0)`) 대신 직관적인 **`signal(0)`** 생성자를 기본으로 제공하며, UI(`serge`)와 백엔드(`orbic`), 그래픽 엔진·일반 애플리케이션이 공통으로 사용할 수 있는 **플랫폼 중립 반응형 그래프**를 제공합니다.
- **단일 `Copy` 핸들(`Signal<T>`) + 내부 스레드 모드 분리 (확정, 2026-11-19)**:
  - 크로스플랫폼 컴포넌트 시그니처와 비동기 캡처 시 타입 마찰을 없애기 위해 기본 공개 타입은 단일 `Copy` 아레나 핸들 **`Signal<T>`**로 통일합니다(`!Send` 로컬 값만 `LocalSignal<T>` 옵트인).
  - 내부 구현은 타깃별로 분기해 단일 스레드 경로(WASM 웹 및 네이티브 메인 스레드)에서는 원자적 락 없는 인덱스 아레나로, 멀티스레드 공유 경로에서는 `Send + Sync` 스토리지로 동작합니다.
- 읽기 참조 대여와 명시적 변경 요청 규칙을 타입 수준에서 강제합니다.
- 시그널·메모·이펙트는 생성된 소유 스코프(컴포넌트·기능·요청)에 속하고, 스코프가 해제되면 아레나 슬롯을 반환합니다. 해제된 핸들 접근은 조용한 오동작이 아니라 감지되는 실패여야 합니다.
- `memo`는 읽기 전용 파생 값(`Memo<T>`)을 돌려주며 호출자가 직접 쓸 수 없습니다. 한 번의 변경에 대해 이펙트는 의존 경로가 여러 갈래여도 한 번만 실행됩니다. `update`·`with` 클로저 안에서 다른 시그널을 읽고 쓰는 것은 허용되며 패닉이 아닙니다(제안). 소유 스코프 밖에서 만든 시그널은 프로세스 수명의 루트 스코프에 속합니다(제안).
- **읽기·쓰기 표면 (제안, 2026-11-24)**: `get()`·`set()`·`update()`·`with()`에 더해, `T: Clone`이면 `sig()`로 읽습니다(`serge`의 `ui!` 문법 2번과 같은 표기). `Signal<T>`는 `+=` 같은 복합 대입과 `Signal<bool>::toggle()`을 제공합니다. Phase 1의 아레나는 스레드 로컬이며, 핸들을 만든 스레드가 아닌 곳에서 접근하면 감지되는 실패(패닉)입니다. 멀티스레드 공유 스토리지는 Phase 2에서 붙입니다.
- **공유 시그널의 중첩 대여 (확정, 2026-11-30)**: `shared_signal`의 `update`·`with` 안에서 다른 공유 시그널을 읽거나 쓰면, 그 값을 다른 스레드가 쥐고 있을 때 기다립니다. 경합만으로는 실패하지 않습니다. 실패(패닉)하는 경우는 둘입니다. 같은 스레드가 갱신 중인 값을 다시 대여할 때와, 여러 스레드가 서로 상대가 쥔 값을 기다려 영원히 멈출 때(반대 순서 대여)입니다. 후자는 한 스레드만 실패하고 나머지는 이어서 진행합니다. 같은 값을 읽는 중에 다시 읽는 것은 허용합니다. 쓰기는 락 대기열에 들어가지 않고 재시도로 잡으며, 다른 값을 쥐지 않은 새 읽기는 기다리는 쓰기에 양보합니다.
- **공유 시그널의 용도와 비용 (제안, 2026-12-02)**: `shared_signal`은 설정, 연결 상태, 진행률처럼 드물게 바뀌는 제어 상태를 스레드 사이에 나누는 용도입니다. 읽기와 쓰기는 매번 프로세스에 하나인 등록부에서 시그널을 찾느라 그 잠금을 잠깐 잡습니다(등록부 잠금은 찾는 동안만 쥐고, 값의 잠금은 시그널마다 따로입니다). 쓰기는 다른 스레드가 값을 쥐고 있으면 양보하거나 잠들며 다시 시도하고(현재 구현은 네이티브에서 64번 양보한 뒤 50 µs씩 잠듭니다), 그동안 다른 값을 쥐지 않은 새 읽기도 기다립니다. 다른 스레드의 관찰자는 `drain_shared_updates` 사이에 쓰기가 몇 번 있었든 무효화를 한 번 받고 마지막 값만 봅니다. 그래서 120fps 실시간 스트림처럼 샘플마다 쓰는 데이터는 §2.1의 `SharedRingBuf<T>`에, 프로세스 사이라면 그 OS 공유 메모리 모드(`MappedRing<T>`, `hyve`의 `shm` 피처)에 쓰고, 읽는 쪽이 필요할 때 스냅샷을 읽습니다. [구현](../crates/hyve-state/src/shared.rs)

### 2.3 `hyve-serde` · `hyve-validate` · `hyve-parser` (직렬화·검증·파서·범용 스키마)
- **단일 내부 바이너리 와이어 포맷 (`rkyv` 확정, 2026-11-19)**: 내부 직렬화는 `rkyv`(MIT, `bytecheck` 검증 기반 제로카피 역직렬화)를 단일 기준으로 사용해 Tier 2 Shm IPC·MSA·SSR 상태·고속 Dual-Rail을 한 코덱으로 통합하고, JSON(`serde_json`) 등 외부 표준 포맷은 어댑터로 분리합니다.
  - **호환 규칙 (제안)**: `rkyv` 아카이브는 스키마 진화를 지원하지 않으므로(공식 기능 비교표, 2026-11-24 확인: https://rkyv.org/feature-comparison) 고속 레일은 양쪽의 `#[model]` 스키마가 같을 때만 쓰고, 다르면 표준 레일(JSON 어댑터)로 폴백합니다(`hyperish/docs` `02-core-contracts.md` §5). 신뢰 경계를 넘어온 바이트는 `bytecheck` 검증을 거친 뒤에만 접근합니다. 포맷 제어 피처(엔디언 `little_endian`/`big_endian`, 정렬 `aligned`/`unaligned`, 포인터 폭 `pointer_width_16`/`32`/`64`)는 패밀리 전체에서 `little_endian` + `aligned` + `pointer_width_32` 한 조합으로 고정하고, 기본값에 기대지 않고 명시적으로 켭니다. 수신 측은 본문을 정렬된 버퍼로 받아 복사 없이 접근합니다. `usize`/`isize`는 타깃의 포인터 폭이 아니라 이 피처가 정한 폭(기본 32비트)으로 직렬화되므로, WASM(32비트)과 네이티브(64비트)가 같은 조합을 써야 같은 아카이브를 읽습니다(`rkyv` 크레이트 문서 "Format control", 2026-11-24 확인: https://docs.rs/rkyv/latest/rkyv/ · 피처 이름은 `cargo info rkyv@0.8.18`로 확인). `usize`/`isize`는 이 폭 차이 때문에 와이어 타입이 아닙니다. `#[model]` 필드와 `#[server]` 전송 인자에 쓰면 컴파일 타임 진단이며 `u32`/`u64`를 쓰라고 안내합니다(제안, 2026-11-24). 신뢰할 수 없는 바이트의 검증은 중첩 깊이 128을 넘으면 실패합니다. `rkyv`의 고수준 API는 깊이 한도 없이 검증하므로 `hyve-serde`가 한도를 둔 검증기를 직접 씁니다(제안, 2026-11-24). 스키마 지문은 `#[model]` 정의에서 컴파일 타임에 계산하며, 그 모델이 포함하는 모든 모델과 코덱 포맷 버전(위 포맷 제어 조합 포함)을 반영합니다. 지문을 싣는 자리와 불일치 시의 폴백은 `03-adapters-and-pipeline.md` §3이 정합니다.
  - **JSON 어댑터 (제안)**: `#[model]`의 JSON 표현은 값을 잃지 않습니다. 64비트 이상 정수는 JSON 수(배정밀도 부동소수)가 정확히 표현하는 범위 안이면 수로, 벗어나면 10진 문자열로 싣고, 디코더는 그런 필드에서 두 표현을 모두 받습니다. `NaN`과 무한대는 문자열 `"NaN"`, `"Infinity"`, `"-Infinity"`로 싣습니다. 그래서 같은 값이 두 레일에서 같은 결과를 내고, `version` 같은 흔한 정수 필드는 `hyperish/docs` `03-api-protocol.md`대로 JSON 수로 남습니다. 이 표현으로도 옮길 수 없는 타입(스트리밍 핸들 등)을 가진 모델은 JSON 어댑터 구현을 컴파일 타임에 거부합니다. `#[model]`의 JSON 필드명은 `camelCase`입니다(`hyperish/docs` `03-api-protocol.md` §1). 신뢰할 수 없는 입력을 받는 디코더는 중첩 깊이와 크기 한도를 가지며, 수치는 구현이 정하고 문서화합니다(Phase 1 기본값: 깊이 128, 16 MiB). 스키마가 없는 값(`Value`, 오류의 `details`)은 정수를 언제나 정확한 JSON 수로 싣고 부동소수는 언제나 소수점이나 지수를 붙여, 표준 레일을 거쳐도 고속 레일과 같은 값으로 복원됩니다. 문자열로 바꾸는 규칙은 필드 타입을 아는 `#[model]` 필드에만 적용합니다(제안, 2026-11-24).
- `hyve-validate`는 설정·에셋·UI·서버에 같은 모델 검증과 스키마를 제공합니다. 필드에는 `len`, `range`, `pattern`, `check`를 쓸 수 있고 모델 전체에는 `check`를 쓸 수 있습니다. 알 수 없는 키는 컴파일 시 진단합니다. [패턴·불변조건 문법](#validation-rules)
- `hyve-parser`는 매크로 구문 분석(`hyve-macros`, `serge-macros`, `orbic-macros`)과 런타임 스키마·에셋·데이터 포맷 파싱을 모두 뒷받침하는 저할당 파서 콤비네이터/토크나이저 기반을 제공합니다. `hyve-parser`와 `hyve-diagnostics`는 매크로 크레이트의 빌드 의존성이므로 `hyve-macros`나 진입 크레이트(`hyve`)에 의존하지 않습니다.

<a id="validation-rules"></a>

#### 패턴과 사용자 불변조건 (Phase 2 설계 확정, 2026-11-26)

- 문자열 필드의 `#[validate(pattern = r"^[A-Z]{2}$")]`는 Rust `regex` 문법의 검색입니다. 전체 일치를 원하면 앵커를 씁니다. `String`과 `Option<String>`에 적용하고 `None`은 건너뜁니다. 매크로가 잘못된 패턴을 리터럴 위치에서 진단하고, 실행 시 같은 패턴은 한 번 컴파일해 재사용합니다. 실패한 규칙 이름은 `pattern`입니다. [regex의 문법](https://docs.rs/regex/1.13.2/regex/#syntax)
- `#[validate(check = crate::is_valid)]` 필드 규칙은 `fn(&FieldType) -> bool`을, `#[model(check = crate::valid_interval)]`은 필드 간 관계를 검사하는 `fn(&Model) -> bool`을 받습니다. 동기·무부수효과 검증 함수이며 `false`는 해당 필드 경로 또는 모델 경로(루트는 `$`)의 `check` 위반입니다. 중첩 모델 아래에서는 기존 경로를 유지합니다. 기존 `Validate::validate_at`의 위반 목록에 누적하고 서버에서도 재검증합니다. [기존 오류와 경로 타입](../crates/hyve-validate/src/lib.rs)
- 스키마에는 패턴 원문과 사용자 검증의 유무를 보존합니다. OpenAPI에는 `x-hyve-regex` 문자열과 `x-hyve-check: true`로 노출합니다. JSON Schema의 `pattern`은 다른 정규식 방언을 사용하며, 임의의 Rust 함수를 외부 스키마로 표현할 수 없습니다. 완료 기준은 네이티브·WASM의 동일 입력·오류 경로, 중첩 모델 실패, 잘못된 패턴·함수 서명의 컴파일 진단, OpenAPI 확장값 일치입니다. [JSON Schema 정규식](https://json-schema.org/understanding-json-schema/reference/regular_expressions)

### 2.4 `hyve-api` (범용 규격 인터페이스 통합)
- 모듈·프로세스·네트워크 경계를 넘는 서비스·리소스·이벤트 계약(Contract)과 `#[server]` 인라인 서버 함수 계약을 정의합니다. `hyve` 자체는 HTTP나 OpenAPI 같은 특정 프로토콜 규격을 포함하지 않으며, 백엔드(`orbic`)가 이 범용 스키마·인터페이스를 읽어들여 컴포넌트 라우터 바인딩이나 OpenAPI 문서로 변환합니다. `#[server(POST "/projects")]`의 메서드·경로 인자도 `hyve`는 해석하지 않고 계약 디스크립터에 바인딩 메타데이터로 그대로 싣습니다. 이를 HTTP 라우트로 해석하는 주체는 `orbic`뿐입니다.
- 경로·쿼리 값을 모델로 받는 `Path<T>`와 `Query<T>`, 목록 응답과 커서 요청의 `Page<T>`와 `CursorParams`는 `hyve-api`가 정의하고, `orbic` 핸들러와 `serge` 라우트 컴포넌트가 함께 씁니다. 경로 자리표시자는 `{이름}` 형태입니다(제안).
- **생성 코드의 경로 (제안, 2026-11-24)**: 매크로가 만드는 코드는 진입 크레이트 `::hyve`의 경로로 `hyve` 항목을 가리킵니다. `hyve`를 직접 의존하지 않는 크레이트(예: 진입 크레이트 `orbic`만 의존하는 공유 크레이트)를 위해, `hyve`를 재수출하는 프레임워크는 매크로가 받는 `crate = <경로>` 인자를 미리 붙여 넘기는 전달용 속성을 자기 proc macro 크레이트에 두고 그것을 내보냅니다(`#[orbic::model]` → `#[::orbic::__private::hyve::model(crate = ::orbic::__private::hyve)]`). `pub use hyve::model` 같은 단순 재수출로는 생성 코드의 경로가 바뀌지 않습니다. 이 인자는 `hyve`를 재수출 경로로만 닿는 픽스처 크레이트(`hyve-tests-indirect`)가 확인합니다. 사용자가 쓰는 문법은 아래 한 가지입니다.
- **클라이언트 빌드의 이름 사용 (제안, 2026-11-24)**: 본문이 빠지는 빌드에서도 시그니처에 적힌 타입(`Ctx<T>` 인자 제외)은 생성 코드가 계속 가리키므로 그 `use`는 쓰이지 않는다는 경고를 받지 않습니다. 본문에서만 쓰는 이름은 본문 안에서 가져오거나 `server` 피처 뒤에 둡니다.
- **문법 (제안, 2026-11-24)**: `#[server(<메서드> "<경로>")]` 한 가지 형태이며 인자는 필수입니다. 메서드는 `hyperish/docs` `03-api-protocol.md` §2의 `GET`, `POST`, `PATCH`, `DELETE` 중 하나이고 경로는 `/`로 시작합니다. `#[server_ctx]`는 `Ctx<T>` 타입의 함수 인자에만 붙입니다. 그 밖의 형태는 컴파일 타임 진단입니다. 본문 제거는 함수가 선언된 크레이트의 `server` 피처로 갈립니다(`orbic/docs/01-dx-and-dsl.md` §2).
- **호출 스텁 계약 (확정, 2026-11-24)**: 함수 이름으로 부르는 것은 어느 빌드에서나 스텁입니다. 스텁은 원본 함수의 전송 인자를 같은 순서로 받고, 고속·표준 두 레일에서 같은 요청 모델과 같은 오류를 주고받습니다. `server` 피처가 켜진 빌드에서는 핸들러 본문이 계약 디스크립터에 함께 묶이며, 본문에 닿는 길은 `orbic`의 `.handle(...)` 등록을 거친 요청 파이프라인뿐입니다. 그래서 서버와 UI가 한 프로세스에 있어도(포트 없는 테스트, 단일 바이너리) 호출은 가드를 건너뛰지 않습니다.
  - **인자**: `#[server_ctx]`가 아닌 인자만 전송합니다. 0개면 빈 요청, 1개면 그 값 자체가 요청 모델(래퍼 없음), 2개 이상이면 선언 순서대로 인자 이름을 필드명으로 하는 하나의 요청 모델로 묶습니다. `Valid<T>` 인자는 스텁에서 `T`로 받고, 검증은 서버가 신뢰 경계에서 항상 다시 수행합니다. 전송 인자는 `hyve-serde`로 직렬화되는 타입이어야 하며, 아니면 컴파일 타임 진단을 냅니다.
  - **오류**: 스텁은 `HyveResult<T>`를 그대로 돌려주며, 서버 오류의 종류(`Domain`/`Infra`/`Internal`)·`code`·`details`·재시도 가능 여부·`requestId`를 어느 레일에서든 똑같이 복원합니다. 고속 레일은 이 필드를 결과에 그대로 싣고, 표준 레일은 어댑터의 오류 변환이 같은 정보를 왕복 가능하게 보존합니다(`orbic/docs/03-adapters-and-pipeline.md` §1).
  - **신뢰 경계**: 고속 레일도 클라이언트와의 경계입니다. `Internal` 오류의 원문과 내부 타입명은 어느 레일로도 내보내지 않습니다(`hyperish/docs` `02-core-contracts.md` §2).
  - **전송 실패와 재시도 (제안, 2026-11-24)**: 전송 자체의 실패는 스텁이 `Infra` 오류로 돌려주며 `code`는 `transport_unavailable`(연결 불가), `timeout`, `decode_failed`, `cancelled`(호출자가 취소, 2026-11-24 추가) 중 하나입니다. 스텁은 `Valid<T>` 인자를 보내기 전에 같은 규칙으로 먼저 검증해, 실패하면 네트워크 호출 없이 `invalid_request`를 돌려줍니다(서버 재검증은 그대로입니다). 스키마 불일치 폴백(`03-adapters-and-pipeline.md` §3.3, 전송이 수행)을 빼면 스텁과 전송은 스스로 재시도하지 않고 멱등 키도 붙이지 않습니다. 재시도는 호출자가 정합니다.
  - **전송과 와이어 형식 (제안, 2026-11-24)**: 스텁이 전송을 찾는 방법, 고속 레일의 와이어 형식, 표준 레일 매핑은 `03-adapters-and-pipeline.md` §3이 정합니다.

### 2.5 비동기 런타임과 외부 의존성 (확정, 2026-11-24)

- §1의 코어 크레이트(`hyve-core`, `hyve-state`, `hyve-serde`, `hyve-validate`, `hyve-config`, `hyve-trace`, `hyve-api`)는 비동기 런타임에 의존하지 않습니다. 스폰, 타이머, 비동기 I/O는 코어에 두지 않고 `orbic`, `serge`, 테스트 런타임이 가집니다.
- 패밀리의 네이티브 비동기 런타임은 `tokio`입니다(외부 의존성, 포크하지 않음). `orbic`의 포크 대상 중 `tokio-tungstenite`가 `tokio` 전용이고 `quinn`의 기본 런타임도 `tokio`라서(2026-11-24 `cargo info` 확인), 다른 런타임을 고르면 경계마다 변환 계층이 생기기 때문입니다. 웹(WASM)에서는 브라우저 이벤트 루프를 씁니다.
- `#[hyve::test]`는 네이티브에서 `tokio` 현재 스레드 런타임으로 비동기 테스트를 실행합니다. 이 런타임은 진입 크레이트 `hyve`의 `test` 피처에만 들어 있고 기본으로는 꺼져 있어, 일반 빌드와 WASM 빌드는 `tokio`를 링크하지 않습니다. `wasm32` 타깃에서 `#[hyve::test]`를 쓰면 Phase 1에서는 컴파일 타임 진단입니다(제안).
- proc macro 크레이트는 Rust 항목(구조체, 함수 시그니처)의 해석에 `syn`·`quote`·`proc-macro2`를 외부 의존성으로 쓰고, DSL 고유 문법과 진단은 `hyve-parser`·`hyve-diagnostics`가 맡습니다(제안).

## 3. 확정 MIT 포크 스택 및 내부 코어 `unit optimization` 타깃 (2026-11-19 확정)

전 크레이트는 **순수 `MIT` 라이선스**를 유지하기 위해 `MIT` 단독 또는 `MIT OR Apache-2.0`(MIT 선택) 크레이트만 포크합니다(`hyperish/docs` `05-development-rules.md` §7).

표의 버전·라이선스는 crates.io 레지스트리(`cargo info <크레이트>@<버전>`)에서 2026-11-24에 확인한 스냅샷입니다. 확정된 것은 베이스 크레이트의 선택이며, 포크 기준 리비전은 착수 시점에 다시 확인해 고정합니다.

| 모듈 | 베이스 크레이트 (확인 버전 · 라이선스) | 포크 후 내부 코어 개조(1·2단계 `unit optimization`) 방향 |
|---|---|---|
| `hyve-serde` | `rkyv` (`0.8.18`, `MIT`) · 외부 어댑터 `serde_json` (`1.0.154`, `MIT/Apache-2.0`) | `#[model]` 직결 및 `bytecheck` 검증 제로카피 경로 고정 (0할당 포인터 캐스팅 유지) |
| `hyve-state` | `reactive_graph` (`0.3.0-rc1`, `MIT`) · 아레나 설계 레퍼런스 `slotmap` (`1.1.1`, `Zlib` 단독 — 포크·편입 없이 레퍼런스 전용) | 범용 멀티-런타임·`AnySubscriber` 동적 디스패치 전면 제거 → 자체 구현 단일 스레드 무잠금 인덱스 아레나 + **SoA(값 배열/구독자 비트셋 분리)** 개조 |
| `hyve-parser` | `winnow` (`1.0.5`, `MIT`) | 제로카피 슬라이스 파싱을 `hyve` 진단 스팬과 직결 |
| `hyve-diagnostics` | `ariadne` (`0.6.0`, `MIT`) | 컴파일 타임/런타임 스팬·수정 가이드 출력 경량화 |
| `hyve-core` | `ulid` (`3.0.0`, `MIT`), `bytemuck` (`1.25.2`, `MIT/Apache-2.0/Zlib`), `rtrb` (`0.4.1`, `MIT OR Apache-2.0`) / `crossbeam-queue` (`0.3.14`, `MIT/Apache-2.0`) | `#[repr(C)]` POD 검증 + `SharedRingBuf<T>` 인프로세스/OS `shm` 안전 스냅샷·`ReadGuard` 직결 |

**착수 방식 (2026-11-24, `hyperish/docs` `05-development-rules.md` §7의 8번 규칙 적용)**

| 모듈 | 방식 | 근거 |
|---|---|---|
| `hyve-serde` | `rkyv` `=0.8.18` 고정 의존(`default-features = false`, `std`·`bytecheck`·포맷 제어 조합) | 개조 방향(`#[model]` 직결, 검증된 제로카피 접근)이 공개 API로 됨. derive가 참조하는 경로를 `hyve-serde` 재수출로 돌리고 워크스페이스의 `unsafe_code = "deny"` 아래에서 통과하는 것을 확인함 |
| `hyve-serde` (JSON) | `serde_json` 대신 자체 코덱 | §2.3의 JSON 규칙(손실 없는 수 표현, 입력 한도, `camelCase`)은 타입 단위로 두 레일에 똑같이 적용돼야 함. `serde` derive와 `serde_json`으로는 수 처리를 모든 경로에서 가로채는 래퍼가 필요하므로, `#[model]`이 인코더·디코더를 직접 생성하는 한 단계 경로가 더 적은 변환과 의존으로 끝남. 확정된 "외부 어댑터 `serde_json`"을 바꾼 것 |
| `hyve-state` | `reactive_graph`를 레퍼런스로 삼은 자체 구현 | 개조 방향이 런타임과 아레나를 통째로 바꾸는 것이라 원본을 감쌀 수 없음. 원본은 프리릴리스(`0.3.0-rc1`)이고 `rust-version`이 `1.88`이며 비동기 런타임 계열 의존(`any_spawner`, `futures`, `async-lock`)과 `slotmap`(`Zlib`)을 끌어옴(2026-11-24 `cargo tree` 확인). 표의 SoA 분리(값 배열·구독자 비트셋)는 하지 않음(확정의 실행 방식을 바꿈, 2026-11-25): 원본 대비 측정에서 느린 시나리오가 없고, 드러난 병목은 값 배치가 아니라 재실행의 간선·범위 정리였으므로 그것을 고침(`05-implementation-plan.md` 원본 대비 측정) |
| `hyve-core` | `Ulid`와 `SharedRingBuf<T>`는 자체 구현, `bytemuck` `=1.25.2` 고정 의존 | `ulid` 크레이트는 `rand`를 끌어오고 규격이 작음. `rtrb`·`crossbeam-queue`는 소비형 큐라서, 최신 샘플을 덮어쓰고 찢어짐 없이 스냅샷하는 `SharedRingBuf`의 의미와 다름. 두 크레이트는 레퍼런스로만 씀 |
| `hyve-parser` | winnow 1.0.5의 완전 입력 ASCII 토큰 루프를 MIT 소스로 편입 | 시간 리터럴과 dotenv 이름의 슬라이스·스팬을 유지합니다. 기준 커밋, 라이선스와 비교 방법은 [포크 기록](05-implementation-plan.md#파서-비교)에 있습니다. |
| `hyve-diagnostics` | ariadne 0.6.0의 단일 소스 캐시 편입 | 이름을 빌려 쓰고 같은 파일의 모든 오류가 행 인덱스 하나를 공유합니다. |

외부 의존성(포크하지 않음, 2026-11-24 `cargo info` 확인): `tokio` (`1.54.1`, `MIT`), `syn` (`2.0.119`, `MIT OR Apache-2.0`. `3.0.10`이 있지만 `rkyv`의 의존 트리가 `syn` 2(`munge_macro`)와 3(`rkyv_derive`)을 모두 끌어와 어느 쪽을 써도 추가 컴파일이 없으므로 널리 쓰이는 2를 씀, 2026-11-24 `Cargo.lock` 확인), `quote` (`1.0.47`, `MIT OR Apache-2.0`), `proc-macro2` (`1.0.107`, `MIT OR Apache-2.0`), `bytecheck` (`0.8.3`, `MIT`), 컴파일 실패 테스트용 `trybuild` (`1.0.119`, `MIT OR Apache-2.0`. 최신 `1.0.125`는 `rust-version` `1.88`이라 리졸버 3이 최소 Rust 버전에 맞는 `1.0.119`를 고름. 진단 스냅샷은 안정 툴체인 CI에서만 비교), 난수 `getrandom` (`0.4.3`, `MIT OR Apache-2.0`, `wasm32-unknown-unknown`에서는 `wasm_js` 피처), 브라우저 시계 `js-sys` (`0.3.107`, `MIT OR Apache-2.0`, `wasm32-unknown-unknown` 전용), `wasm32` 테스트용 `wasm-bindgen-test` (`0.3.80`, `MIT OR Apache-2.0`). 이 목록에 없는 의존성은 `hyperish/docs` `05-development-rules.md` §7의 외부 의존성 규칙에 따라 추가 기록합니다.

`hyve` 명령(`apps/hyve-cli`)의 외부 의존성(포크하지 않음, 2026-12-03에 레지스트리의 각 `Cargo.toml`에서 라이선스 확인): `cliclack` (`=0.5.7`, `MIT`. `hyve new`·`hyve init`·`hyve add`의 질문 화면을 `console` 위에 그림. 소스 편입은 첫 패치가 필요할 때 `hyperish/docs` `05-development-rules.md` §7의 8번 규칙대로), `textwrap` (`=0.16.2`, `MIT`. `cliclack`의 의존성을 직접 고정함. `0.16.4`는 `rust-version`이 `1.88`이고 `icu_segmenter`를 끌어와, 잠금 파일 없이 `cargo install hyve`를 하면 워크스페이스의 `rust-version` `1.85`를 지키지 못함), `signal-hook` (`=0.4.6`, `MIT OR Apache-2.0`. `hyve dev`가 SIGINT·SIGTERM·SIGHUP을 `unsafe` 없는 `flag::register`로 받음), `rustix` (`=1.1.6`, `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`. 이미 `hyve-core`의 `shm`과 `hyve`의 `ipc` 피처가 쓰는 의존성이고, `hyve-cli`가 Unix에서 `termios` 피처를 더 켜 `hyve dev`의 한 글자 단축키를 받음. 이 피처는 크레이트를 늘리지 않음). 이 넷으로 `Cargo.lock`에 패키지 13개가 늘었습니다(`cliclack` 쪽 11개: `cliclack`, `indicatif`, `portable-atomic`, `smawk`, `strsim`, `textwrap`, `unicode-linebreak`, `unit-prefix`, `web-time`, `zeroize`, `zeroize_derive`. `signal-hook` 쪽 2개: `signal-hook`, `signal-hook-registry`). 그중 `unicode-linebreak` (`0.1.5`, `textwrap`이 씀)만 `Apache-2.0` 단독이고 나머지는 `MIT` 단독이거나 `MIT`를 고를 수 있습니다. `unicode-linebreak`는 외부 의존성으로만 쓰고 포크하지 않습니다. [결정 기록](04-open-questions.md) #10, #11

Phase 2 검증 설계에서 선택한 외부 크레이트는 `regex`(조사한 버전 1.13.2)입니다. Phase 3 개발 도구의 기반은 `subsecond`·`dioxus-devtools`·`dx`(검증한 조합 0.7.10)이며 `hyve` 코어의 런타임 의존성으로 두지 않습니다. 모두 MIT 선택이 가능한 외부 도구·의존성입니다(2026-11-26). [regex](https://crates.io/crates/regex/1.13.2) · [Subsecond](https://crates.io/crates/subsecond/0.7.10) · [Dioxus CLI 릴리스](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.10)

2026-11-26에 `hyve-core`의 POD 바이트 뷰와 `hyve-serde`의 정렬 작업 버퍼도 소스 모듈로 편입했습니다. `Pod` 파생과 아카이브 타입·레이아웃은 기존 고정 버전을 사용합니다. [측정과 출처](05-implementation-plan.md#코어-소스-편입-측정)
