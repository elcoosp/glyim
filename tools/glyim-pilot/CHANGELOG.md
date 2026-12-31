# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.10.1] - 2026-12-31

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))
- compile the LedgerGate end-to-end test ([b6a196e](https://github.com/elcoosp/glyim/commit/b6a196e2726e50622c038f001224bad52ecbbf89))
- reject unusable bind addresses as config errors ([ed5825a](https://github.com/elcoosp/glyim/commit/ed5825adaf95a1117b7abdb871f84cfe923fa12d))
- error on corrupt state loads instead of panicking ([3954960](https://github.com/elcoosp/glyim/commit/39549607e44153e16dc1fbad146cdf9a5b1a8ad2))
- error on streams.json entries without ids ([41ef084](https://github.com/elcoosp/glyim/commit/41ef08422da97608840bb20927eb902402583196))

### Dependencies
- update dependencies to latest via upd (majors included) ([289213d](https://github.com/elcoosp/glyim/commit/289213d106cac26e03250942b0931d0bb390136f))

### Documentation
- document the E1000 queue error code ([94210cf](https://github.com/elcoosp/glyim/commit/94210cf576e5262f4de7affe670896f25fe49ca0))

### Features
- add the queue consumer walkthrough ([31b1b60](https://github.com/elcoosp/glyim/commit/31b1b6031cc94f693eddf29892e745ce96e8e503))
- route the queue subcommand without config ([72a97b0](https://github.com/elcoosp/glyim/commit/72a97b07466adbff133dfc0174c0c477bebb0a56))
- export the task-queue seam ([aacc38c](https://github.com/elcoosp/glyim/commit/aacc38c7150eedf14d652378491ec49b07e43ffa))
- dispatch session start from the queue head ([c24923e](https://github.com/elcoosp/glyim/commit/c24923e2ab20a06c16eddc19462b39aefbbd60c9))
- register the queue CLI module ([2fb96f0](https://github.com/elcoosp/glyim/commit/2fb96f0ed3690b00a1eedcb6bd372a482bd40372))
- add the queue show CLI face ([8aad65e](https://github.com/elcoosp/glyim/commit/8aad65ef9fb2c6b7080ee05c121bdfed05bf783c))
- add the ledger task-queue seam (M1.11) ([e535709](https://github.com/elcoosp/glyim/commit/e535709942d2e3af94bda2277b74901d2db57740))
- add the Queue error variant (E1000) ([96b6852](https://github.com/elcoosp/glyim/commit/96b685266f29c99c697da090b1d6cde19cf458e0))
- depend on glyim-ledger and ledger-schema ([0ab6680](https://github.com/elcoosp/glyim/commit/0ab6680905b9e8ba4e8a7af18e62be632072c115))
- register the LedgerGate in the done pipeline ([40db2e8](https://github.com/elcoosp/glyim/commit/40db2e83945b824b58b11405196f43c01a3088b0))
- wire the LedgerGate through the done-gate config ([2f38e31](https://github.com/elcoosp/glyim/commit/2f38e31e7d065fac2b6d787b92a3575161f168a6))
- add the LedgerGate consuming ledger next ([99c5f25](https://github.com/elcoosp/glyim/commit/99c5f25879658b196f8b0c203e3d0c71887b3f02))

### Miscellaneous
- reduce RG-07 panic surface ([c2cb5b8](https://github.com/elcoosp/glyim/commit/c2cb5b827bb8140a3c717279a419a8fbbf88239b))
- export the ledger gate module ([502a18b](https://github.com/elcoosp/glyim/commit/502a18b98ddc57e349d7714c7e8e1aa64fa33057))

### Refactor
- reduce RG-07 panic surface (part 7) ([e3da43a](https://github.com/elcoosp/glyim/commit/e3da43a3f1d2c7f680c20b285c9101a5f964ad6a))
- reduce panic surface in ledger, gsx, vm, runtime and agents ([65f98a3](https://github.com/elcoosp/glyim/commit/65f98a3285446e8fca70b645f84bd71c6c5967e8))
- convert example and bench panic sites into error propagation ([015976b](https://github.com/elcoosp/glyim/commit/015976b41b9c1156f5660aad37603ab652ebd3f2))

### Testing
- assert the queue-head shape, not a gap ID (gap registry is empty) ([2d31981](https://github.com/elcoosp/glyim/commit/2d3198185b200a6118843804c3236b2aea8de063))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.10.1
