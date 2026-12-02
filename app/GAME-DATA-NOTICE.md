# D2R 게임 데이터 고지

`game_dictionary.json`은 아이템 식별자, 장비 유형, 허용 접사, 단일 수치 범위 및 OCR 대조에 필요한 koKR/enUS 이름·문구만 정규화한 파생 인덱스입니다. 원본 테이블·전체 로컬라이제이션·이미지·폰트는 배포 ZIP에 없습니다.

- 게임 수치/유형: [blizzhackers/d2data @ 51e7826e](https://github.com/blizzhackers/d2data/tree/51e7826e67515f4a84583ebaa882339aeeb99758/json), `json/` = Reign of the Warlock, `json/base/` = 기본 D2R. 미러 저장소의 [MIT 고지](https://github.com/blizzhackers/d2data/blob/51e7826e67515f4a84583ebaa882339aeeb99758/LICENSE)는 `LICENSE-d2data.txt`에 포함했습니다.
- 게임 문자열: [ResurrectedTrader/D2ItemToolkit @ 029069e3](https://github.com/ResurrectedTrader/D2ItemToolkit/tree/029069e3c76cb8de5dddd3ccddfb641bc8af54f4/data/d2r), D2R 빌드 91735로 표기된 `strings`의 `koKR`·`enUS` 및 제한적인 `strings-legacy` 이름 별칭. 이 미러의 [LICENSE](https://github.com/ResurrectedTrader/D2ItemToolkit/blob/029069e3c76cb8de5dddd3ccddfb641bc8af54f4/LICENSE)는 MIT가 미러의 소스 코드에만 적용된다고 명시합니다. 미러 코드는 가져오지 않았습니다.
- Diablo II / Diablo II: Resurrected 게임 데이터와 현지화 문구는 Blizzard Entertainment의 것입니다. 미러 프로젝트의 MIT 라이선스가 Blizzard 게임 자산의 재배포 권리를 부여한다고 해석하지 않습니다. 이 도구는 Blizzard와 제휴하거나 승인받은 제품이 아닙니다.

적용 범위: 여러 수치를 동시에 표시하는 효과, 캐릭터 레벨 연동, 특정 장비 조합 보너스, 판본별 수치가 서로 다르거나 소켓 삽입의 영향을 받는 경우는 안전하게 단일 숫자를 확정할 수 없으면 원래 OCR을 보존합니다. Traderie에서 확인한 숫자 prop ID만 전송하며, 나머지 변동 옵션은 응답에 똑같은 의미의 숫자 필드가 있을 때만 표본 안에서 비교합니다.

## 3.4 변동값 템플릿

`roll_templates.json`은 위 사전에 없는 표시 유형과 베이스별 룬 보너스를 보충하는 파생 인덱스입니다. 원본 `gems`, `propertygroups`, `sets`도 같은 d2data 커밋에서 읽되 ZIP에 넣지 않습니다. 게임 수치 변경 커밋 `85b25c0608acd1b88cc88f0a76a24eeb1fa9a5c5` (2026-11-14 UTC)를 [블리자드 3.4 패치 공지](https://news.blizzard.com/ko-kr/article/24316567/ii-16) 및 [CASC 빌드 3.4.95032 교차 출처](https://d2r.org/data/sources)와 대조했습니다. 현지화 파일은 빌드 91735이며 3.4의 전체 원본 문자열이라고 주장하지 않습니다.

기본은 판본 공통 수치만 사용합니다. 최신 RotW 래더/오프라인 획득품 또는 LoD 최신 획득품을 확실히 아는 경우에만 해당 판본을 선택하고 다시 인식하세요. 단일 값으로 검증된 변동 롤만 검색 후보입니다. 게임 버전을 모르거나 정체/베이스가 불확실하면 원본을 상세 수정에서 확인하세요.
