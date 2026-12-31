# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.10.1] - 2026-12-31

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))
- pass the baseline path to the skip line ([ee30a23](https://github.com/elcoosp/glyim/commit/ee30a23270ecb0be646a6c957a9039ebbf190f31))

### Dependencies
- update dependencies to latest via upd (majors included) ([289213d](https://github.com/elcoosp/glyim/commit/289213d106cac26e03250942b0931d0bb390136f))

### Documentation
- add unsafe-allowlist-check walkthrough example ([ca2f9fc](https://github.com/elcoosp/glyim/commit/ca2f9fc32ba00f4cb55e6fd15b2ee66c82ee875e))
- add the baseline ratchet consumer walkthrough ([e06dada](https://github.com/elcoosp/glyim/commit/e06dadadbb00f7f4f1267cbe99fefdc113dec0bd))

### Features
- complete compiler-phase mocks and evidence the metrics ratchet ([7966ef4](https://github.com/elcoosp/glyim/commit/7966ef4afdef2fd10ee76117e24dd55b185803a4))
- wire diagnostics, surface, spec, stdlib, tooling and stability readiness gates ([615191e](https://github.com/elcoosp/glyim/commit/615191ef63551255eda806d5c78b2bb8a0ab64c2))
- add UnsafeAllowlist loader and outside-counter ([f78e902](https://github.com/elcoosp/glyim/commit/f78e9024aefa04abbef7951ae5a5c4bee5a743e7))
- add the five M0.6 ratchet counters ([96916da](https://github.com/elcoosp/glyim/commit/96916da87f0d38ac28955c155ee4aa06bf2b8c0c))

### Miscellaneous
- fix non-test counter false positives and cut panics ([0a893c6](https://github.com/elcoosp/glyim/commit/0a893c6284ae6e11902f8c37c662edf8eae7791b))

### Performance
- add unsafe-outside-allowlist throughput bench ([c90596c](https://github.com/elcoosp/glyim/commit/c90596c6d1a1bd218e51f41ea90b34780f836557))

### Refactor
- reduce RG-07 panic surface (part 7) ([e3da43a](https://github.com/elcoosp/glyim/commit/e3da43a3f1d2c7f680c20b285c9101a5f964ad6a))
- convert example and bench panic sites into error propagation ([015976b](https://github.com/elcoosp/glyim/commit/015976b41b9c1156f5660aad37603ab652ebd3f2))
- exempt std reclamation from_raw from CT-1 count ([076ac5d](https://github.com/elcoosp/glyim/commit/076ac5d19ca00aabf05074973f53a01cddee3bf2))

### Testing
- add CT-8 unsafe-allowlist ratchet ([eddc098](https://github.com/elcoosp/glyim/commit/eddc098fe75cd311fff97a3f231d157eaac2e47f))
- pin the M3.1 zero-raw-constructor DoD metric ([8e74d5f](https://github.com/elcoosp/glyim/commit/8e74d5f33707b96ec43e2a7bb6f3e61ecd52fcca))
- extend the baseline example to 12 keys ([44c614c](https://github.com/elcoosp/glyim/commit/44c614c1135ff9af663d001ac577f9bb9355bf2f))
- pin the ADR register completeness contract ([2668785](https://github.com/elcoosp/glyim/commit/26687852d67e0ebf0c148d5ec7f01052287f5370))

### build
- add serde and toml deps for the allow-list ([a411577](https://github.com/elcoosp/glyim/commit/a4115773cf8dae3fb2bb6ef979583c6943a8544c))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.10.1
