# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.11.0] - 2026-12-12

### 5.x
- packaging (metadata, overflow-checks, CHANGELOG, release workflow, install script) ([f0e451a](https://github.com/elcoosp/glyim/commit/f0e451a3375e31555b2c10ad120163c3fca123e4))

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))

### Documentation
- update workspace crate and example counts ([074132d](https://github.com/elcoosp/glyim/commit/074132d03cc6a01e2e453b7ca28b69f79ca4c50c))
- document structured fuzzing and updated example count in README ([593f73c](https://github.com/elcoosp/glyim/commit/593f73c73949eeef0200145dd2ee6b0e0b6786e5))
- list --opt-bisect-limit in the CLI surface ([5479097](https://github.com/elcoosp/glyim/commit/547909770493804698ee0b4f7791cd9ec914fbf7))
- embed the generated status block, fix claims ([a5e44d6](https://github.com/elcoosp/glyim/commit/a5e44d6e55e2321f2c29dfc4a74fff3f47d6f0eb))
- add mascot illustrations to GFM callout alerts ([fd5d5b6](https://github.com/elcoosp/glyim/commit/fd5d5b6aafda1c46c09df573dc97fa68a70b957a))
- update header with theme-aware vector logo wordmark ([4dbef1c](https://github.com/elcoosp/glyim/commit/4dbef1ccea1f819c5df36e865ab6e842db8ce965))
- document the rails and the 12-key ratchet ([22a646b](https://github.com/elcoosp/glyim/commit/22a646bde5f6f1c5bb42605da72a4fadf17586c0))
- embed the generated readiness status block ([6e9f73c](https://github.com/elcoosp/glyim/commit/6e9f73ca54d59752d9452b044ad002c718b50f33))
- sync the interrupt and math seams ([a6b8dd0](https://github.com/elcoosp/glyim/commit/a6b8dd043456b93cdc7294a3eeaefbd26ae04c69))
- sync the stack and fuel seams and examples ([0694226](https://github.com/elcoosp/glyim/commit/0694226bc7ce65c64cfe1a89973cc56ad39dd047))
- sync the float seam and fix the OP_DEREF mnemonic ([dcb772b](https://github.com/elcoosp/glyim/commit/dcb772b8e8fc4748dc9aa82430fa8fed6d7f922c))
- sync the aggregate and projection seams and examples ([05e4052](https://github.com/elcoosp/glyim/commit/05e4052ec510011477e33c3c40d6a06289ea132d))
- sync the calls and strings seams and the examples ([87d23a0](https://github.com/elcoosp/glyim/commit/87d23a08ec12d6d6572a88fcd3f9f9192d71213e))
- sync the cast and memory seams and the examples ([2ea3bf3](https://github.com/elcoosp/glyim/commit/2ea3bf35c25cefaef91447baa0a01d959dee0c2b))
- sync the assertion and drop seams and the examples ([bd9a049](https://github.com/elcoosp/glyim/commit/bd9a0498fa2ce672d826792c7e70aa105934cad3))
- sync the cache metrics and data-flow seams ([9df1c48](https://github.com/elcoosp/glyim/commit/9df1c4857f8e5e10915dfe9779675eb3b0c6a28f))
- sync the cost and window seams and the examples ([f020427](https://github.com/elcoosp/glyim/commit/f020427ec57561bed686c2b91e57b849fe18a45c))
- sync the branches and state seams and the examples ([d0179f2](https://github.com/elcoosp/glyim/commit/d0179f2c0ec69432b4dfce8a0a00dc13e061a22a))
- sync the callgraph and run-diff seams ([689136f](https://github.com/elcoosp/glyim/commit/689136ffabadc7380ebababe4183262e2c38e072))
- sync the watch and diff seams and the examples ([8a89a2e](https://github.com/elcoosp/glyim/commit/8a89a2edaf4c7599973c2e3845041e5a500ffdfe))
- sync the new seams and the example inventory ([24aa14d](https://github.com/elcoosp/glyim/commit/24aa14d798e420a95596b1ba594dda7bfd9847c5))
- sync the profile seam and the example inventory ([2b0b113](https://github.com/elcoosp/glyim/commit/2b0b1137d91e94885132e5bfc0be5e8edec8158d))
- sync the bytecode capability list and example inventory ([9db245e](https://github.com/elcoosp/glyim/commit/9db245eab0f4c20c15652b5154f2ccfe08be1b17))
- sync the async and disasm capability lists ([530e3d0](https://github.com/elcoosp/glyim/commit/530e3d01595be77fcbeb1730047eb2db247404b4))
- sync the bytecode capability list with the seams ([e241e84](https://github.com/elcoosp/glyim/commit/e241e84ecdadfd7070d2f8672b46dbcd35f67913))
- sync the bytecode capability lists with the image seam ([c61cb6b](https://github.com/elcoosp/glyim/commit/c61cb6be65e3065640b08ec248123383ad35422b))
- sync the async and gap lists with the closure ([90e655a](https://github.com/elcoosp/glyim/commit/90e655a5bf7930053119c5f937c9c620e92accd9))
- sync the capability lists with the new lsp features ([fb57347](https://github.com/elcoosp/glyim/commit/fb5734773f7765066da5b2859e066d831689e8ee))
- sync the capability lists with the file operations ([7c97a26](https://github.com/elcoosp/glyim/commit/7c97a26179d5db8c7e0052cf0473a32c7994bddb))
- sync the capability list with the new lsp surface ([ac93e15](https://github.com/elcoosp/glyim/commit/ac93e1512d8f3fd233c6a6e3ff8626bbf8203ddc))
- sync both capability lists with the new lsp surface ([05c4a9b](https://github.com/elcoosp/glyim/commit/05c4a9b6635ae8f11488c4077bbc3d05757c233a))
- sync both capability lists with the new lsp surface ([27ce3cc](https://github.com/elcoosp/glyim/commit/27ce3cc5c96f4fdcddf16d538555292389279f16))
- sync the capability list with the lsp surface ([1bf08cb](https://github.com/elcoosp/glyim/commit/1bf08cbc91cbaf512a14606ed9422303a7f64e61))
- sync both capability lists with the lsp surface ([dddc41b](https://github.com/elcoosp/glyim/commit/dddc41b5e94533524a83a03f5f087d0810c99757))
- list the document-link and linked-editing capabilities ([2358c76](https://github.com/elcoosp/glyim/commit/2358c76e64c5c89be47ca7537124a8a7b562b55a))
- list workspace and related diagnostics walkthroughs ([58a5162](https://github.com/elcoosp/glyim/commit/58a5162622763ea2b5c22a10d17f40c42954182a))
- list goto-implementation, pull diagnostics, walkthroughs ([5f8c122](https://github.com/elcoosp/glyim/commit/5f8c122a5ed7e3f7f743316fbfb6759f30776582))
- list goto-declaration, the log file, and walkthroughs ([bf117be](https://github.com/elcoosp/glyim/commit/bf117bebd57353d9b8e3f3120b487fac04898a50))
- list inlay hints and sync the lsp capability list ([e31db4e](https://github.com/elcoosp/glyim/commit/e31db4e65e41134451170ebe24e58e9d7f2341b5))
- list call hierarchy and signature help ([1711075](https://github.com/elcoosp/glyim/commit/171107532252dcdda341d2950206c4d0fc207f35))
- list semantic tokens, sync the lsp capability list ([a289bed](https://github.com/elcoosp/glyim/commit/a289bed9340adc992808a1d0aad4b1df3542bf42))
- list selection ranges and type definition ([1b2fb4d](https://github.com/elcoosp/glyim/commit/1b2fb4d0ba4c432368af6af3b1b8ac805549f148))
- list document highlight and prepare rename ([15114e4](https://github.com/elcoosp/glyim/commit/15114e475a35f565f57e62e78abad680c49d515f))
- document the exemption faces, fix the faces drift ([9f8cdbd](https://github.com/elcoosp/glyim/commit/9f8cdbd8ccd550c0b06161515c9852248aaba4ab))
- document the gaps audit and unwitness faces ([ce4b273](https://github.com/elcoosp/glyim/commit/ce4b2738e8883c424a7d7b3c4f6fc3f6a9163140))
- document the gaps open and retract faces ([d3e7298](https://github.com/elcoosp/glyim/commit/d3e729860e92d1e30f65004cd20f916de7e329d3))
- document the gaps write faces, fix drift ([34adbca](https://github.com/elcoosp/glyim/commit/34adbcabcf7d05a46220d540ec349e214a159a56))
- document the release-check and prune faces ([3daf474](https://github.com/elcoosp/glyim/commit/3daf4742304cd3b558dbfaef4b82c76610a4b896))
- document the extend and audit faces, fix drift ([ccf39ef](https://github.com/elcoosp/glyim/commit/ccf39ef4bfce126637393f42644f74d7c135523b))
- document the handoff and revoke faces ([1cd5c7c](https://github.com/elcoosp/glyim/commit/1cd5c7c4b2408efdf5659528f3ac6e1fa0985b0d))
- document the waiver health and grant faces ([8c9da01](https://github.com/elcoosp/glyim/commit/8c9da0122bb95d267645686b51d2d221e1308c0b))
- document the evidence store and status gates ([270be03](https://github.com/elcoosp/glyim/commit/270be0370825956dd2694366b1af1fa58db335ce))
- document render-gaps and the committed corpus dir ([63e35c3](https://github.com/elcoosp/glyim/commit/63e35c3345afaced9b9e674e4ba379db71c6480e))
- document the gates and verify ledger commands ([164ff05](https://github.com/elcoosp/glyim/commit/164ff05bea78ef7eb759429a2df5dcaf44748f41))
- document the matrix and trend bench gates ([9ce89b8](https://github.com/elcoosp/glyim/commit/9ce89b880591f0f6d0326e1004317182d53ea6f4))
- document the budget and history bench gates ([6c367d5](https://github.com/elcoosp/glyim/commit/6c367d5ccfcb1a972c81c22c600f22d505ae04a7))
- document the ledger diff and bench scale slices ([89fd081](https://github.com/elcoosp/glyim/commit/89fd081423ad6b3577f5a90e42738d01e7a8c041))
- add status to the ledger subcommand enumeration ([4aba533](https://github.com/elcoosp/glyim/commit/4aba533dab0a6436e867db8568045980944fe849))
- document compute and status ledger CLI subcommands ([3c64a99](https://github.com/elcoosp/glyim/commit/3c64a9994581bbe1fe4a711746b1a1790b3e9fcb))
- enforce SKILL.md rules (jsDelivr logos, absolute links, remove license sections) ([76a425d](https://github.com/elcoosp/glyim/commit/76a425d76c75d0f8c60672f8f7bab635825b4714))
- extend the ledger tooling row and example list ([7248fd7](https://github.com/elcoosp/glyim/commit/7248fd77dd54a79ff360edf3971c04431a15a1f0))
- document --emit=run mode and interp backend options ([433eef8](https://github.com/elcoosp/glyim/commit/433eef8d83c7662a70fa39b456ceb6094b6a3140))
- reconcile README/CHANGELOG with the M2.3 slice ([3062b63](https://github.com/elcoosp/glyim/commit/3062b633b40fa071b8f486b66bdbf2309615157b))
- reconcile README/KNOWN_GAPS/CHANGELOG with the registry ([0e16dd6](https://github.com/elcoosp/glyim/commit/0e16dd6e72cc4d86cb5455a6300519113560b037))
- reconcile README/TECHSTACK/CHANGELOG with landed state ([54da35b](https://github.com/elcoosp/glyim/commit/54da35b5b5a99f3015eb4e45747d7fcb26196440))
- fix README, TECHSTACK, CONTRIBUTING drift ([f6531cf](https://github.com/elcoosp/glyim/commit/f6531cf87818df05e5c425e34eb2b0278928467c))
- fix drift (gsx row, MSRV 1.95, zero-allow, TECHSTACK v2) ([2a4a04d](https://github.com/elcoosp/glyim/commit/2a4a04d46790c3fc05ca8a4eeceb121507bd39b8))
- add repository map and gates section ([4de34d0](https://github.com/elcoosp/glyim/commit/4de34d02d6b7789256819f8900e6cd1f8665955b))
- add architectural design outline for first-class GSX view syntax ([6f48447](https://github.com/elcoosp/glyim/commit/6f4844724fa617e8ec87c0ea71b874fc4bb4d44d))
- document resolver semantics — greedy BFS, single-version-per-name (P2-F6) ([7e30b3a](https://github.com/elcoosp/glyim/commit/7e30b3a0185532b738d18242c58e003b51c0884a))
- readme ([1b22a09](https://github.com/elcoosp/glyim/commit/1b22a094e847e0a701a273d218b1ea1567d3d115))
- readme & subplans ([f66ad18](https://github.com/elcoosp/glyim/commit/f66ad181b2e39334905773ebe4985d443208c98c))

### Features
- witness-reduction consumer walkthrough example ([40b28ab](https://github.com/elcoosp/glyim/commit/40b28ab17ff7ea6a44fab9a9c7c3ea4d6088f6d9))
- CST delta-debugging with the token-fallback ladder ([32778e3](https://github.com/elcoosp/glyim/commit/32778e3630d8d6eeabb696307ce60decac575ebf))
- exit and diagnostic repro checks over the pipeline seam ([7b76fc2](https://github.com/elcoosp/glyim/commit/7b76fc2043030a1da3b6680f569a442427f91a1e))
- crate root with the ReproCheck driver-seam docs ([163f73b](https://github.com/elcoosp/glyim/commit/163f73b5e1a28d0a72e51dfd557ddf2f58647f28))
- M1.4 fixture annotation grammar, codemod and gates ([#206](https://github.com/elcoosp/glyim/pull/206)) ([6a798c9](https://github.com/elcoosp/glyim/commit/6a798c9dbbc7d9cd815e344db46330663fd46f54))

### Miscellaneous
- readme ([bd95a18](https://github.com/elcoosp/glyim/commit/bd95a181eb118edf7255fb91275c2d9be59ae90f))
- readme ([6b0e7d9](https://github.com/elcoosp/glyim/commit/6b0e7d99ee2b9e949f967e2a18c238cc9584e0ac))
- production-readiness plan phase 0 partial ([edb27db](https://github.com/elcoosp/glyim/commit/edb27db9b7ed8d88039435cee0687e5d7169069b))
- migrate to LLVM 23 via inkwell git master + llvm-sys 231 ([a22c25e](https://github.com/elcoosp/glyim/commit/a22c25e0f6fab94ec3839feb1938a84751bbe668))
- up readme ([5654a7b](https://github.com/elcoosp/glyim/commit/5654a7b2d1f8af7097d9470cfcc88d6f98deaf35))
- up readme ([c01dec0](https://github.com/elcoosp/glyim/commit/c01dec0f1366652af29e705e8e2c35afd1ead6df))
- up readme ([2b9331a](https://github.com/elcoosp/glyim/commit/2b9331a50f51da7209315867f6450780609e996b))
- up readme ([fea84b1](https://github.com/elcoosp/glyim/commit/fea84b151a851f583ce1b42d9b05ba3e9f537598))
- up readme ([c69a5a0](https://github.com/elcoosp/glyim/commit/c69a5a042159a11593cfd4ebee29f3dede17620d))
- up readme ([1f3b827](https://github.com/elcoosp/glyim/commit/1f3b8272f04549a4b88de188050fa5bdf2846754))
- up readme ([d6aaa58](https://github.com/elcoosp/glyim/commit/d6aaa5826456f50dfe098560ed8b5d272e0d3d61))
- up readme ([b36dcd3](https://github.com/elcoosp/glyim/commit/b36dcd32ab309bfc6b3956df363f9b3ffea48d2a))
- fmt ([6d15210](https://github.com/elcoosp/glyim/commit/6d15210895a0cc569c9513a09930ea57205c3fbd))

### Refactor
- migrate Span accessors to the (lo,len) API ([31c7644](https://github.com/elcoosp/glyim/commit/31c76447a0d41dd9d2e0be8b902b3a86cf3a7caa))

### Testing
- reduction-throughput bench across repro shapes ([9a7ee66](https://github.com/elcoosp/glyim/commit/9a7ee667aca333028fee0bc90e1c600b7e37fb3a))
- pin plan M4.5 minimality and ladder acceptance ([dd5ebe0](https://github.com/elcoosp/glyim/commit/dd5ebe09a4b9b25eb75045da0a1ab52505c09e02))

### build
- declare the reducer crate manifest ([3491cc4](https://github.com/elcoosp/glyim/commit/3491cc443c4ebf14adda9a1de7cc5520bd4ad9e1))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/glyim-reduce-v0.10.0...glyim-reduce-v0.11.0
