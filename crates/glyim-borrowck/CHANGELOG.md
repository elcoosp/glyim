# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.11.0] - 2026-12-12

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))
- migrate test fixtures to the CT-2 error carrier ([63b4a39](https://github.com/elcoosp/glyim/commit/63b4a395170d2e6308f37aeaa641bb75a4c81d3b))

### Documentation
- add borrowck_oracle_walkthrough example ([68582cd](https://github.com/elcoosp/glyim/commit/68582cd2e9ed80463c6704e400654cdb834fb240))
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
- add Vercel documentation link to Cargo.toml ([fdb8ee6](https://github.com/elcoosp/glyim/commit/fdb8ee6d94017be0cfcfe29d58829b3c28be2f2e))
- enforce SKILL.md rules (jsDelivr logos, absolute links, remove license sections) ([76a425d](https://github.com/elcoosp/glyim/commit/76a425d76c75d0f8c60672f8f7bab635825b4714))

### Features
- expose public oracle module ([ebb4caf](https://github.com/elcoosp/glyim/commit/ebb4caf6c31e1c86720f434e6e778d8aa22a3133))
- add Datalog-style reference borrowck oracle ([d3997ba](https://github.com/elcoosp/glyim/commit/d3997bafce4d70eaad418bec7f257939460174b9))
- migrate twophase bodies to unknown fill ([2bf09fa](https://github.com/elcoosp/glyim/commit/2bf09faba18898e68b39689d862dc543894c00c6))
- migrate lib bodies to unknown fill ([391eb55](https://github.com/elcoosp/glyim/commit/391eb557f3d7262383f41bd393fb9e1345447d03))

### Miscellaneous
- readme ([bd95a18](https://github.com/elcoosp/glyim/commit/bd95a181eb118edf7255fb91275c2d9be59ae90f))
- describe the glyim-borrowck crate ([29c89a0](https://github.com/elcoosp/glyim/commit/29c89a0bd99814842738a0a8a0eaa41196e85893))
- inject missing metadata and point to root README ([b882afb](https://github.com/elcoosp/glyim/commit/b882afb23084c5526362e2dcf8ebde2bb9c7e855))
- inject precisely curated keywords for crates.io ([af1b8e1](https://github.com/elcoosp/glyim/commit/af1b8e10a8b186832055c1bcd825ad665c562ec0))

### Performance
- add reference_oracle watch benchmark ([a505038](https://github.com/elcoosp/glyim/commit/a50503819163bac49ee641b844593ef2ef4e2dc4))

### Refactor
- swap std maps for Fx maps (CT-9 M3.9) ([9f688d4](https://github.com/elcoosp/glyim/commit/9f688d43b963637362d6d87135b22ace4ee91543))
- swap std maps for Fx maps (CT-9 M3.9) ([cf31780](https://github.com/elcoosp/glyim/commit/cf31780daff7b12e0ff106c016d2c7f2bcc5f685))
- migrate id construction to from_usize ([bfc1b81](https://github.com/elcoosp/glyim/commit/bfc1b81605ef1528660024fb59033b8ea4d77233))
- migrate id construction to from_usize ([e660b4c](https://github.com/elcoosp/glyim/commit/e660b4c2a5e9ae37a3d5aa7935db18f8b67c864f))
- migrate id construction to from_usize ([02393a9](https://github.com/elcoosp/glyim/commit/02393a9bef46a58523d62947062052b32af7e387))
- migrate id construction to from_usize ([2a2f1bc](https://github.com/elcoosp/glyim/commit/2a2f1bc3e872a64ad49044588c801b51574890e1))
- index inline operand pair in read visitor ([ab1e86a](https://github.com/elcoosp/glyim/commit/ab1e86a2c100cda071450549f0ca2dedba945c00))
- index inline operand pair in move analysis ([23871c7](https://github.com/elcoosp/glyim/commit/23871c72f41065caf788ccc3bd14e82e694623aa))
- use from_usize instead of from_raw ([c8f62ae](https://github.com/elcoosp/glyim/commit/c8f62aed9d8800465399704115071a573024c217))
- walk two-phase stmts without a range index ([56b1d2b](https://github.com/elcoosp/glyim/commit/56b1d2bfa2778126b8662871faa86293653260f2))

### Testing
- wire borrowck_oracle module into test suite ([eab00f5](https://github.com/elcoosp/glyim/commit/eab00f5bd74ae5825b2de75e830a1c92842d5947))
- add differential test suite against reference oracle ([ed5b4be](https://github.com/elcoosp/glyim/commit/ed5b4bed3c8a7cd28a31cb31fc9ca257f2b48737))
- add proptest regression seeds for borrowck oracle ([3314145](https://github.com/elcoosp/glyim/commit/33141455e15413482b84313566a932daf8144990))
- construct ids via from_usize in tests ([4e7075f](https://github.com/elcoosp/glyim/commit/4e7075f6491ef2bcd2b834bd1598347ec005b0fd))
- construct ids via from_usize in tests ([6d8aa14](https://github.com/elcoosp/glyim/commit/6d8aa14a50152c819900da61980305e1595d8900))
- construct ids via from_usize in tests ([d347600](https://github.com/elcoosp/glyim/commit/d3476004a341fb0c8a81cc974fd4110cd01b6cde))
- construct ids via from_usize in tests ([dcd6c57](https://github.com/elcoosp/glyim/commit/dcd6c574b2b5754ecb7bf2b5c5fe026827513720))
- construct ids via from_usize in tests ([4b713e2](https://github.com/elcoosp/glyim/commit/4b713e24d567f24834cc275efcd0cf17ec85d6b3))
- construct ids via from_usize in tests ([df0a71e](https://github.com/elcoosp/glyim/commit/df0a71e15e8b62b76c1345a92b2a0f801e39bd04))
- construct ids via from_usize in tests ([511d164](https://github.com/elcoosp/glyim/commit/511d164bbf70747b2eebec3027c110d536c62183))
- construct ids via from_usize in tests ([4d2bc95](https://github.com/elcoosp/glyim/commit/4d2bc95769660872741e8cf0ac97ad023a68ea60))
- construct ids via from_usize in tests ([fb97dc3](https://github.com/elcoosp/glyim/commit/fb97dc357b90a44cf76954af94a9367f5c466cd6))
- construct ids via from_usize in tests ([5594204](https://github.com/elcoosp/glyim/commit/5594204b45b4ae4ff3074d8e47a0dcc529af00d0))
- construct ids via from_usize in tests ([c3bfc9c](https://github.com/elcoosp/glyim/commit/c3bfc9ce172f971c7cdb8a5f2b136bc01923f950))
- construct ids via from_usize in tests ([2ba2597](https://github.com/elcoosp/glyim/commit/2ba25978e6fbdbe8bda0ba7c69ee966ac18d94ea))
- construct ids via from_usize in tests ([3c6d50a](https://github.com/elcoosp/glyim/commit/3c6d50aae1e9878fe996ff93138045ccc044f177))
- construct ids via from_usize in tests ([1b4290e](https://github.com/elcoosp/glyim/commit/1b4290e9532141d0b8b6f7d80d308c1aa9f22a1b))
- migrate span accessors to the (lo,len) API ([1836766](https://github.com/elcoosp/glyim/commit/1836766ad89dcdc3f342aaa1e5d841d3937e3f3b))
- construct binaryop via binary_op ([f4db613](https://github.com/elcoosp/glyim/commit/f4db61335719b098354167cef8b7f379996b00ae))
- construct binaryop via binary_op ([e275ee3](https://github.com/elcoosp/glyim/commit/e275ee3e6cae9f6cdac6b1542fd5dc73d2570593))
- construct binaryop via binary_op ([4a71470](https://github.com/elcoosp/glyim/commit/4a7147036e33dd0a668072ea996de7681b4dc279))

### build
- register reference_oracle bench and proptest ([68ce476](https://github.com/elcoosp/glyim/commit/68ce476aa2d70a4e5b6c4aa077c9f632938ea116))
- depend on rustc-hash for the CT-9 ratchet ([9c639e4](https://github.com/elcoosp/glyim/commit/9c639e4f06def562617105d53c70a0065c37dd9e))

### style
- reflow glyim-borrowck (rustfmt 1.100) ([f4d2bf7](https://github.com/elcoosp/glyim/commit/f4d2bf7af2c0e6e4e6b4d3715cc4170b684d5e9f))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.11.0
