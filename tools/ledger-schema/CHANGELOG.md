# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.10.1] - 2026-12-31

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))

### Dependencies
- update dependencies to latest via upd (majors included) ([289213d](https://github.com/elcoosp/glyim/commit/289213d106cac26e03250942b0931d0bb390136f))

### Features
- make RG-01 no-ICE gate measurable via ICE scan evidence ([c8893a0](https://github.com/elcoosp/glyim/commit/c8893a014940e86576dafdc08a10538d98427e7e))
- measure RG-03 optimizer validity with translation validation ([2e8852f](https://github.com/elcoosp/glyim/commit/2e8852f3e923aaf299f235367237c3a95e95a73b))
- wire RG-02 backend-agreement gate to differential evidence ([ba1eb9a](https://github.com/elcoosp/glyim/commit/ba1eb9abd755a86b42a03e83f5dc390a10e3bb12))
- make RG-11/13/15 performance gates measurable ([86ee74e](https://github.com/elcoosp/glyim/commit/86ee74e31e4d48fc4ba4ec19470b858996afd414))
- measure RG-21 stdlib coverage and benchmark budgets ([75708c2](https://github.com/elcoosp/glyim/commit/75708c208c1e4dc098d13740d69dd1a5d7f7daa8))
- wire RG-08 mutation gate to mutation-run records ([6d4487e](https://github.com/elcoosp/glyim/commit/6d4487eba848b617a90fcc9ec2fca9a732d80963))
- wire RG-19 platform-matrix gate to committed CI evidence ([45a64ce](https://github.com/elcoosp/glyim/commit/45a64ce94e661562707c6ff60086ee07358dfa07))
- wire RG-24 fuzzing gate to campaign records ([e23422f](https://github.com/elcoosp/glyim/commit/e23422fbdf7644d9cbe2179fb68a3e86511aeb9d))
- wire RG-18 supply-chain gate evidence ([dbe5082](https://github.com/elcoosp/glyim/commit/dbe50828e666bb3abbc2d8ed3d3e7cb391a7cabb))
- wire performance readiness-gate measurements (RG-04/11/12/13/16/17) ([b5267f7](https://github.com/elcoosp/glyim/commit/b5267f7ef6a3ca5ce03456196fc71a0620d6590a))
- wire diagnostics, surface, spec, stdlib, tooling and stability readiness gates ([615191e](https://github.com/elcoosp/glyim/commit/615191ef63551255eda806d5c78b2bb8a0ab64c2))
- feature-scoped run-fail/ui ladder rungs ([641f770](https://github.com/elcoosp/glyim/commit/641f770ea292eb0b08db8a013ff31a43e0ce18e8))
- add the error-code coverage diagnostic codes ([c6e7341](https://github.com/elcoosp/glyim/commit/c6e73413dd3242b9b671b08c739ecb971a63e81a))
- re-export the extractor faces from the schema root ([35c127b](https://github.com/elcoosp/glyim/commit/35c127b09f02f67c0012e30cc171c8eb2dca17e9))
- add the five remaining §3.5 inventory extractors ([63e60de](https://github.com/elcoosp/glyim/commit/63e60de3f506c56062b40cb97638dbabd4a94296))
- recognize the divergence witness marker ([6855ae5](https://github.com/elcoosp/glyim/commit/6855ae5eaeb3a13aeeec2f3b9401c44d75d31181))
- mount the gates module with re-exports ([71308b1](https://github.com/elcoosp/glyim/commit/71308b15640d975f7cc854b1c915cfcfdfe19137))
- add the release-gate registry schema ([428b747](https://github.com/elcoosp/glyim/commit/428b7474556bced25f92e8124e17546a1c577c0e))
- export policy schema types and load_policy ([fcb676a](https://github.com/elcoosp/glyim/commit/fcb676ab046ffd7f0e21a1507a9dcb29bb2e8a9e))
- add level-computation policy schema and loader ([f2c57ef](https://github.com/elcoosp/glyim/commit/f2c57ef07bf054ed119d7c424b150ae17e98b5b8))

### Miscellaneous
- fix non-test counter false positives and cut panics ([0a893c6](https://github.com/elcoosp/glyim/commit/0a893c6284ae6e11902f8c37c662edf8eae7791b))

### Testing
- bench every inventory extractor family ([ec2efa5](https://github.com/elcoosp/glyim/commit/ec2efa53c27958125d2428fcbabdda956f34679e))

### build
- depend on the glyim parser for stdlib items ([e1b6165](https://github.com/elcoosp/glyim/commit/e1b61653e3df24cee7d7330961e9a27d4b0e9149))

### ledger
- wire RG-05/RG-14 incremental evidence and record measurements ([15226e3](https://github.com/elcoosp/glyim/commit/15226e330022c4f0508542c06785964e39563634))
- compute L5 hardening axes from fuzz and mutation evidence ([a331439](https://github.com/elcoosp/glyim/commit/a3314392b7f8d7fb32b72313097577d0affd4c62))
- RG-23 edition policy and stability tags ([71da26b](https://github.com/elcoosp/glyim/commit/71da26b2e7e26a54c0e4ac17827aa78d2816b301))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.10.1
