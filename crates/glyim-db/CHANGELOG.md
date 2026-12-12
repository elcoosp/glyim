# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
## [0.11.0] - 2026-12-12

### Bug Fixes
- make every CI/nightly/release-plz job pass locally ([#297](https://github.com/elcoosp/glyim/pull/297)) ([1a230fa](https://github.com/elcoosp/glyim/commit/1a230fa053825cf664851604eeae97134d6368b2))
- eviction events skip unlabeled paths ([69f024a](https://github.com/elcoosp/glyim/commit/69f024acc456e05d0d546d7cbe9215879540582c))
- recover poisoned TyCtx locks instead of panicking ([5ca89f0](https://github.com/elcoosp/glyim/commit/5ca89f0603fc203a89402f07f674a928fc23696c))

### Documentation
- update workspace crate and example counts ([074132d](https://github.com/elcoosp/glyim/commit/074132d03cc6a01e2e453b7ca28b69f79ca4c50c))
- document structured fuzzing and updated example count in README ([593f73c](https://github.com/elcoosp/glyim/commit/593f73c73949eeef0200145dd2ee6b0e0b6786e5))
- list --opt-bisect-limit in the CLI surface ([5479097](https://github.com/elcoosp/glyim/commit/547909770493804698ee0b4f7791cd9ec914fbf7))
- walkthrough registers through the length gate ([2143c35](https://github.com/elcoosp/glyim/commit/2143c352773c9802b8bdd71813f5b9bd2a189745))
- embed the generated status block, fix claims ([a5e44d6](https://github.com/elcoosp/glyim/commit/a5e44d6e55e2321f2c29dfc4a74fff3f47d6f0eb))
- add mascot illustrations to GFM callout alerts ([fd5d5b6](https://github.com/elcoosp/glyim/commit/fd5d5b6aafda1c46c09df573dc97fa68a70b957a))
- update header with theme-aware vector logo wordmark ([4dbef1c](https://github.com/elcoosp/glyim/commit/4dbef1ccea1f819c5df36e865ab6e842db8ce965))
- demo QueryContext file_text and Interner len ([44f5e62](https://github.com/elcoosp/glyim/commit/44f5e6247240bce6ac0e9ec426e51cfd7f707495))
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
- add the cache metrics consumer walkthrough ([3cfc958](https://github.com/elcoosp/glyim/commit/3cfc958227b6d4c516a0e262694108dc568d9013))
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
- add compile_cache_walkthrough consumer example ([1e5efdd](https://github.com/elcoosp/glyim/commit/1e5efddb56ec2224b1201adff95769c0f49c0315))
- add status to the ledger subcommand enumeration ([4aba533](https://github.com/elcoosp/glyim/commit/4aba533dab0a6436e867db8568045980944fe849))
- document compute and status ledger CLI subcommands ([3c64a99](https://github.com/elcoosp/glyim/commit/3c64a9994581bbe1fe4a711746b1a1790b3e9fcb))
- add Vercel documentation link to Cargo.toml ([fdb8ee6](https://github.com/elcoosp/glyim/commit/fdb8ee6d94017be0cfcfe29d58829b3c28be2f2e))
- enforce SKILL.md rules (jsDelivr logos, absolute links, remove license sections) ([76a425d](https://github.com/elcoosp/glyim/commit/76a425d76c75d0f8c60672f8f7bab635825b4714))

### Features
- store Symbols in the mono cache ([5016772](https://github.com/elcoosp/glyim/commit/501677246f66a38647cfd9c01fcaf1aa1e411958))
- overwrite_query_cache_hash_for_test helper for M6.8 ([723a2be](https://github.com/elcoosp/glyim/commit/723a2be704d24928445a60c2eb182504fc21787a))
- wire incr_verify_trace + AtomicBool flag onto Database ([de31380](https://github.com/elcoosp/glyim/commit/de31380c7c27600fb1f3869bb5ac2185c6d13709))
- M6.8 incr_verify module + Database seam storage ([868d57f](https://github.com/elcoosp/glyim/commit/868d57fa1a9e3607157a4cc88031ca0111bc9cde))
- M6.9 query rebuild trace + render_rebuild_report ([34d9a75](https://github.com/elcoosp/glyim/commit/34d9a75555c249f0dcd5ee80a8174fa230a4f0f1))
- cache diagnostics in ErasedQueryEntry + accessors (M6.5) ([bbdbfff](https://github.com/elcoosp/glyim/commit/bbdbfffb8262a1f49dd656bc88811a823759c2f4))
- register rebuild_trace module + Database.rebuild_trace field ([8a07d7e](https://github.com/elcoosp/glyim/commit/8a07d7ebef3540fee575c9bf8c073075d10b9224))
- wire query_cache field + re-export body_queries ([9682920](https://github.com/elcoosp/glyim/commit/96829201117aa229c2be95df85478aeec18fed2c))
- M6.4 type-erased body-query cache storage ([7a5408c](https://github.com/elcoosp/glyim/commit/7a5408c55004942f2fc71ac3be2c033b6244168a))
- SourceFile hash, Durability, ConfigFingerprint (M6.2) ([43b4a76](https://github.com/elcoosp/glyim/commit/43b4a76946b2ad7024cf475e4522b47c66d76c58))
- Database impl of item_tree_fingerprint + re-export ([74ab72e](https://github.com/elcoosp/glyim/commit/74ab72e2d9cf42ef8feb4311676be27e945b617e))
- item_tree_fingerprint query on QueryContext (M6.3) ([7ac6c60](https://github.com/elcoosp/glyim/commit/7ac6c60d92170d0361f734f3ad69a3805f04f229))
- impl QueryContext for Database and re-export ([a440324](https://github.com/elcoosp/glyim/commit/a4403244c9321610b978367397b9fbd19ea8bbf6))
- define QueryContext trait for M6 query engine ([61059cb](https://github.com/elcoosp/glyim/commit/61059cbefd9c54eff95e8a81dfda7c58c378d167))
- export the cache metrics module and orphaned tests ([9ce5d5a](https://github.com/elcoosp/glyim/commit/9ce5d5ac6d8ac2aed55587c86b733e0edc9d9f45))
- wire the cache metrics sink into CompileCache ([66e1c61](https://github.com/elcoosp/glyim/commit/66e1c612106084121448ed22cff8c03366bfa975))
- add the cache metrics seam (sink, fold, render) ([f1b317e](https://github.com/elcoosp/glyim/commit/f1b317e4fe4787a82de21d0e474c1f6ee4cb7ad0))

### Miscellaneous
- drop the unused glyim-solve dependency ([f2b062b](https://github.com/elcoosp/glyim/commit/f2b062bdf71365582e02460db0e80370013481cd))
- readme ([bd95a18](https://github.com/elcoosp/glyim/commit/bd95a181eb118edf7255fb91275c2d9be59ae90f))
- describe the glyim-db crate ([e0dd72d](https://github.com/elcoosp/glyim/commit/e0dd72df068f80b5bfac2714f930976cdf5b9e19))
- inject missing metadata and point to root README ([b882afb](https://github.com/elcoosp/glyim/commit/b882afb23084c5526362e2dcf8ebde2bb9c7e855))
- inject precisely curated keywords for crates.io ([af1b8e1](https://github.com/elcoosp/glyim/commit/af1b8e10a8b186832055c1bcd825ad665c562ec0))

### Performance
- dedup set_mono_cache without per-item clones ([44573b4](https://github.com/elcoosp/glyim/commit/44573b4790527efb98d1e8f26ae5caa9d802ffaf))
- bench the cache metrics fold and lookup overhead ([de6f70a](https://github.com/elcoosp/glyim/commit/de6f70a12914491d59e3510252a4802c18e7e2e7))

### Refactor
- swap std maps for Fx maps (CT-9 M3.9) ([db5af5d](https://github.com/elcoosp/glyim/commit/db5af5d07afcd653be2100c4d99f4cc06215a6b9))
- swap std maps for Fx maps (CT-9 M3.9) ([6984407](https://github.com/elcoosp/glyim/commit/69844071104bad10262fa87641415c946d401dc2))
- swap std maps for Fx maps (CT-9 M3.9) ([a5ebd04](https://github.com/elcoosp/glyim/commit/a5ebd0474942782e1bd33ba13b9e536e2be3e0c4))
- swap std maps for Fx maps (CT-9 M3.9) ([765b0fe](https://github.com/elcoosp/glyim/commit/765b0fe7e32824d9ab3906e5a4f97ad9f6ece520))
- migrate id construction to from_usize ([dbb24b9](https://github.com/elcoosp/glyim/commit/dbb24b9cf4561765b9b5f3a48da68463ed4d2181))

### Testing
- feed the alloc pin with Symbols ([fc88321](https://github.com/elcoosp/glyim/commit/fc88321763dabf5c38b3aa49c6aaba6d82fc9ac2))
- pin the clone-free mono-cache dedup by alloc count ([fc675ca](https://github.com/elcoosp/glyim/commit/fc675ca83494f489527497370daa95c62e3f6df3))
- fixture sources register via the gate ([f9bef8f](https://github.com/elcoosp/glyim/commit/f9bef8f002c407fd7a47a1888e8fc8db8ca1a7d2))
- migrate file_text to QueryContext and add dispatch test ([6a0d86f](https://github.com/elcoosp/glyim/commit/6a0d86f5f7829e4e37e3ee98a6068c5db1b351b8))

### build
- depend on rustc-hash for the CT-9 ratchet ([ef219b2](https://github.com/elcoosp/glyim/commit/ef219b20b02e115364abd6c89945be81f39d8922))
- dev-depend on glyim-bench for the alloc pin ([e7b4512](https://github.com/elcoosp/glyim/commit/e7b4512e7d8973c0f7f59eda1c750812f054767e))
- declare the cache metrics bench ([6d473c2](https://github.com/elcoosp/glyim/commit/6d473c2c637d8a89640bc5aac0bd55f02287be8a))

### style
- reflow body queries (rustfmt 1.100) ([2058e1e](https://github.com/elcoosp/glyim/commit/2058e1ef999ac383c38733e8bb39aec3a53a7d60))
**Full Changelog**: https://github.com/elcoosp/glyim/compare/v0.10.0...v0.11.0
