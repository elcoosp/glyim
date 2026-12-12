# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.11.0] - 2026-12-12

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))
- migrate test fixtures to the CT-2 error carrier ([4dde103](https://github.com/elcoosp/glyim/commit/4dde1030871f84e66b754b3437c31324c2577fa5))
- fail niche index overflow instead of writing zero ([79d8b15](https://github.com/elcoosp/glyim/commit/79d8b154023a1955bb69f5e14369d12cf30bc0ab))

### Documentation
- add brute_force_layout_walkthrough example ([0a96b75](https://github.com/elcoosp/glyim/commit/0a96b750adb04fcc60ce2ae161f3645b17cae361))
- update workspace crate and example counts ([074132d](https://github.com/elcoosp/glyim/commit/074132d03cc6a01e2e453b7ca28b69f79ca4c50c))
- document structured fuzzing and updated example count in README ([593f73c](https://github.com/elcoosp/glyim/commit/593f73c73949eeef0200145dd2ee6b0e0b6786e5))
- list --opt-bisect-limit in the CLI surface ([5479097](https://github.com/elcoosp/glyim/commit/547909770493804698ee0b4f7791cd9ec914fbf7))
- walkthrough the checked layout field cursor ([8c6184c](https://github.com/elcoosp/glyim/commit/8c6184c53e3c3e4215d32fc902753a514171b10b))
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
- expose public brute_force oracle module ([ee3768f](https://github.com/elcoosp/glyim/commit/ee3768fc773f3ffda5b6b9a6d9324a6d05a7e500))
- add brute-force layout reference oracle ([6850e8a](https://github.com/elcoosp/glyim/commit/6850e8ab99f9dc6a1da70862279a403f798c3c38))
- reject error and unknown kinds ([7a7dabb](https://github.com/elcoosp/glyim/commit/7a7dabb8afb979732bf0d0159bb3e800e3e99482))
- checked Size/Align/Offset newtypes (CT-3) ([6fd8d69](https://github.com/elcoosp/glyim/commit/6fd8d69645ea87ab7445511ae02c40db39511a12))

### Miscellaneous
- readme ([bd95a18](https://github.com/elcoosp/glyim/commit/bd95a181eb118edf7255fb91275c2d9be59ae90f))
- describe the glyim-layout crate ([6569730](https://github.com/elcoosp/glyim/commit/656973039dc0b6268058b4a43a9cb33954351b5b))
- inject missing metadata and point to root README ([b882afb](https://github.com/elcoosp/glyim/commit/b882afb23084c5526362e2dcf8ebde2bb9c7e855))
- inject precisely curated keywords for crates.io ([af1b8e1](https://github.com/elcoosp/glyim/commit/af1b8e10a8b186832055c1bcd825ad665c562ec0))

### Performance
- add brute_force_layout watch benchmark ([2b0f5d9](https://github.com/elcoosp/glyim/commit/2b0f5d9d839a2fbab0b97d0802f217bd414998f9))

### Refactor
- swap std maps for Fx maps (CT-9 M3.9) ([277415a](https://github.com/elcoosp/glyim/commit/277415a7545614e96be91ab4b3541fb9f6d978d9))
- migrate id construction to from_usize ([883cda7](https://github.com/elcoosp/glyim/commit/883cda755068863b3756ee6b7b7c1a7fe2831896))

### Testing
- wire brute_force_layout module into test suite ([837b150](https://github.com/elcoosp/glyim/commit/837b150ac72e43048de8e39ca5cd2cb2c6d10a74))
- add differential tests against brute-force layout oracle ([ea7b2d3](https://github.com/elcoosp/glyim/commit/ea7b2d3095ea7a3956542165385df3906a2f453b))
- add proptest regression seed for brute_force_layout ([7a45a4c](https://github.com/elcoosp/glyim/commit/7a45a4c2f16c46d4497a8db2539cfdfbd6fab290))
- construct ids via from_usize in tests ([97ab1d8](https://github.com/elcoosp/glyim/commit/97ab1d86576603e40fb5e2c6dd868fa1ff8b452c))
- construct ids via from_usize in tests ([e4d0d18](https://github.com/elcoosp/glyim/commit/e4d0d18d73fcb54f946b6b4967cc51cb71699a1d))
- construct ids via from_usize in tests ([8cdd238](https://github.com/elcoosp/glyim/commit/8cdd238cdadad0c67442daee87a9aa0c784ee80c))
- construct ids via from_usize in tests ([eebad3b](https://github.com/elcoosp/glyim/commit/eebad3baf787fd6950c0976d37357ab16cd513c0))
- construct ids via from_usize in tests ([b3366d5](https://github.com/elcoosp/glyim/commit/b3366d53052b98adfe721092a65cadc1b67bf034))
- construct ids via from_usize in tests ([d19e688](https://github.com/elcoosp/glyim/commit/d19e6883d0d25cff96d039ab361fa486cd901476))
- construct ids via from_usize in tests ([ff41b07](https://github.com/elcoosp/glyim/commit/ff41b079d66311a5e9ad878b97490a02348c75d0))
- differential-test Size, Align and Offset vs u64 ([449a511](https://github.com/elcoosp/glyim/commit/449a5117a3bbc2dded390b354add754da8dd94df))
- register the checked-layout proptest module ([a5a36c9](https://github.com/elcoosp/glyim/commit/a5a36c981d74599b6f8ee2d5ba12cf08e82f7053))
- fuzz harness reads checked accessors ([14e5850](https://github.com/elcoosp/glyim/commit/14e58503368fad7774134d20264b2a6b7daeaadd))
- migrate span accessors to the (lo,len) API ([60eac78](https://github.com/elcoosp/glyim/commit/60eac78f208ff06661e268d771031e93d5dd85f2))
- migrate span accessors to the (lo,len) API ([447f8e1](https://github.com/elcoosp/glyim/commit/447f8e1ef9a832de9116832f37d850ce50a78b09))
- register the checked-arithmetic tests ([0e7dec4](https://github.com/elcoosp/glyim/commit/0e7dec48d59d18c2c670a00a71d633dc79cd099d))
- migrate span accessors to the (lo,len) API ([b6c8f06](https://github.com/elcoosp/glyim/commit/b6c8f0657a0e06cfe9369ea143a75bc03c913163))
- migrate span accessors to the (lo,len) API ([34e6da9](https://github.com/elcoosp/glyim/commit/34e6da95d9ff6ff5df7512fff959cceeecf94530))
- pin checked size/align/offset overflow ([1b47c68](https://github.com/elcoosp/glyim/commit/1b47c68648882a53bb18944dc821bc03bf55d9b4))

### build
- register brute_force_layout bench target ([a6575a2](https://github.com/elcoosp/glyim/commit/a6575a2baa9e5cff641c693894e90e2946250c21))
- depend on rustc-hash for the CT-9 ratchet ([3b22ec5](https://github.com/elcoosp/glyim/commit/3b22ec5e15cdb300123b402eddcb9aa7635add87))
- add the proptest dev-dep for the checked newtypes ([32232be](https://github.com/elcoosp/glyim/commit/32232be1c46f4ead5b3ba31f1f9187aa2f4c3690))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.11.0
