# Changelog

## [0.8.0](https://github.com/hongkongkiwi-ai-lab/beacongateway/compare/v0.7.0...v0.8.0) (2026-12-30)


### Features

* [@mux](https://github.com/mux) UX + Windows updater fix + minimal-first optimization ([#171](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/171)) ([a215012](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a215012ccd37388ffc6d802452e2fe03c9ce1ea5))
* add Antigravity to connect grid and workspace installer ([#292](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/292)) ([4f8ad08](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4f8ad08cb2e114cf5d795f6c2a82095d14ce3b00))
* add autostart and system tray functionality ([#38](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/38)) ([cc99fcf](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/cc99fcf412f24f48edba12b8f0359fa71b5247c6))
* add built-in connector catalog, per-account permissions, and opt-in peer secret sync ([#25](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/25)) ([a2a43db](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a2a43dbe3bfb162918e1759516db0150d71f596e))
* Add custom server configuration fields (env vars, args, headers) ([#54](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/54)) ([37ce0f5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/37ce0f575883680e2ee12354e3bfea48e7a9337e))
* add Homebrew tap support and ad-hoc macOS signing ([#79](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/79)) ([b07f1a3](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b07f1a3a6a11fd1ae944368fa0909838ffb41292))
* add Linux APT repository and install infrastructure ([#85](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/85)) ([473eb1a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/473eb1aeb25c8e01d2111b9e1a82e8fee1a4d4dd))
* add scoped Code Mode workflows and two-tool portals [skip ci] ([933978c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/933978ca63eb2629a65a535ef1fe925a147162fa))
* add select, file_path, and directory_path input types ([#121](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/121)) ([942ee1a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/942ee1ae88f60aa1454bc97cec3839bcacf74454))
* add unified HTTP/HTTPS/SOCKS proxy support and document hosting modes ([#1](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/1)) ([9dd7e8c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9dd7e8c505b924375fb75202344731282c938cea))
* add Wasmtime + WASI Preview 2 WASM plugin runtime and gateway hooks ([#13](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/13)) ([a775cb4](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a775cb46842d10152da8a7d3c22ca92eb9cb4e64))
* API-key inbound auth for headless/remote MCP clients (P1/3) ([#201](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/201)) ([4b5a9bc](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4b5a9bcc73bc301ee7b9591079d7b1166049177a))
* apply McpMux branding to OAuth authorization pages ([#74](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/74)) ([c84e036](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c84e036b13b276520b8433439954303dbe3dbaed))
* Capture and stream process stderr to server log manager ([#63](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/63)) ([96795b0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/96795b0b54ecfaa9743bb9e6045bfc86ddadcc2f))
* capture MCP protocol logging notifications in server connection logs ([#76](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/76)) ([0587741](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/058774135fed2c0220a4900372f665e88eb3dff5))
* **cli:** add encrypted multi-machine sync with hub/spoke OAuth routing ([783f228](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/783f22803a7489a1730aff62e4353d738b4903dd))
* **cli:** add native Windows support via named pipes ([#298](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/298)) ([d64f113](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d64f11360898230db7138502e34658a7673f9874))
* **cloudflare:** add outbound OAuth 2.1, Service Bindings, resilient listTools, and REST MCPs Worker ([#14](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/14)) ([ba1ac3a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/ba1ac3a7f12a9cda0be7479aecd22c5d9ea241cc))
* **console:** surface pending approvals and guide MCP sign-in and setup ([6e45f64](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6e45f645614d68207327dde1802707cd3574b058))
* **console:** surface pending approvals and guide server sign-in and setup ([2e989b8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2e989b8b94a449809feaa481067ee22e63f32ff1))
* **credentials:** central credential profiles and secrets store ([#227](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/227)) ([#299](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/299)) ([e6c8f35](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e6c8f3511cf57d85e2b74baae4acb4dc3063241a))
* **daemon:** doctor reports data and log directories other users can read ([#282](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/282)) ([050791a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/050791a3398f3a7639fee8951a7faf578a6d145b))
* **daemon:** doctor reports where the master key lives ([#286](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/286)) ([9f102d8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9f102d8c1368bda6e5f583a2b8f8afebe7630673))
* declarative REST/OpenAPI connector transport and OpenAPI 3.x importer ([#27](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/27)) ([4405fa3](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4405fa3335fdb3182e176cf34427e8027d29d800))
* declarative triggers, HMAC webhooks, cron scheduler, and reusable workflows ([#28](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/28)) ([5e4f924](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5e4f9246db09f904dc1ce0f83f8198c138484cdd))
* **deploy:** add Cloudflare Workers gateway template and member portal ([faccd40](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/faccd4020672a35a18ef5b56ce17688c0f940fe9))
* **deploy:** support upstream query strings/custom headers and add Cloudflare Container template ([307c81f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/307c81fca5019a177653956a24591de1f600a683))
* desktop App Marketplace, per-account permissions editor, and OpenAPI importer ([#29](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/29)) ([0cd1db5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0cd1db5c14ca592155015827a31052a355607881))
* **featureset:** protect Starter from deletion + clarify mapping popup ([#176](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/176)) ([163ee0b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/163ee0b0ef0ac0166be0ecf9e2f8bad1612dfad3))
* file-based keychain fallback for headless Linux/WSL ([#103](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/103)) ([9b60e0b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9b60e0bbe47a2318e7352efd3ba8b1888f393f38))
* **gateway:** bridge scoped stdio sessions and surface upstream sign-in requests ([5cd62e1](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5cd62e19412795782f3014d935226ebe87091990))
* **gateway:** default FeatureSet for unmapped roots + Mapped workspaces filter ([#175](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/175)) ([7fc50a0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/7fc50a00923f74f752e5c279f60e232c1865c3e5))
* **gateway:** optional network access — bind 0.0.0.0 for LAN sharing ([#200](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/200)) ([9e481e7](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9e481e71b5857d9f67b62a811694034bed3a4400))
* **gateway:** start cached servers on authorized use and trim scoped instructions ([d48e067](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d48e06796875936da26e36f786ff968fad290d69))
* generalized client→Space/FeatureSet mappings + lock-confine (P2/3) ([#202](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/202)) ([2913ecb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2913ecb8098044734ea7ee105533d97834f6c956))
* **headless:** add mcpmux-runtime, mcpmuxd daemon and read-only CLI ([#231](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/231)) ([5d1f34c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5d1f34ca0d0f4c06635c55c16d60ebd3d52dd602))
* **headless:** add scoped tool portals and cached multi-provider web search ([fdb0b45](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/fdb0b4517ac5045e53018cd5d1764e6072e45efd))
* **headless:** embed a local admin console, handle OAuth consent and reload client scopes ([7e0deaa](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/7e0deaa2e4815ee13e577898950c8c7b9e02fc1a))
* **headless:** preserve account URLs across renames and add MCP aliases ([6f754eb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6f754ebdb2129da59c8a3305e554d3100c66cbde))
* **headless:** serve TOML-managed MCP endpoints with isolated sessions and Docker Compose ([9fc7315](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9fc7315481539c4aa26ffecfb60e69abd8b9bed7))
* **headless:** track gateway tool usage and overhaul web console UI ([5220b2c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5220b2c93ddbd420b6ca56e110b7639a1e93f2ed))
* **headless:** track OAuth completion, accept pasted callbacks and isolate named accounts ([4ad0883](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4ad08833a67a9ce2bd2517799c86b2bb7e5ffdb2))
* implement Tauri updater functionality ([#36](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/36)) ([d355c68](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d355c68a4b33901adb7f9be8c0765252f8c3577f))
* in-chat connector discovery, auth links, schema lookup, and parallel tool execution meta-tools ([#26](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/26)) ([3cb8c55](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3cb8c5529c623e1bd05e71a3275e5931ccedbc9b))
* initial release of McpMux desktop app ([72181e2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/72181e2b462f4f70eb586758e8bd029dcb3b7631))
* **library:** add private server library with logo picker and Space import ([#304](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/304)) ([7146cfb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/7146cfb16865e2a8461a5cc3b43effd607ff2a35))
* Mapping/Clients rename + non-localhost consent note (P3/3) ([#203](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/203)) ([87df4a2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/87df4a26fb13e159c09ea8d920c3ce01050c7488))
* **oauth:** identify McpMux with a Client ID Metadata Document for outbound OAuth ([#235](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/235)) ([744a47a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/744a47a343a767e2e13995c75439402764dc1185))
* **oauth:** send McpMux's logo in client registration and keep the client secret ([#252](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/252)) ([371afc5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/371afc54fe0580bd44c061b3018689cb85010650))
* **onboarding:** install, connect, use — auto Starter, auth off on loopback, browser block, [@mux](https://github.com/mux) showcase ([#243](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/243)) ([2f153a3](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2f153a3248fe907835cbe2f1832994fa8bedfa6b))
* organize installed MCPs and improve unified discovery and recovery [skip ci] ([88dcf08](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/88dcf080d282d14684a443610005b28f8b12cb67))
* **peers:** comprehensive peer sync with WASM blobs, tombstones, hooks, and LWW convergence ([3df2579](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3df25792f79adddd7d9668954c552ef2d3e0d95d))
* **peers:** comprehensive peer sync with WASM blobs, tombstones, hooks, and LWW convergence ([81d54ba](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/81d54ba2ee0b8fd7424313deb5b2699363eaa544))
* per-workspace routing via X-Mcpmux-Workspace header + guided folder setup ([#182](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/182)) ([e2ec055](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e2ec0558eada73407addc57902d9f13763cc8aec))
* post-action UX guidance, ConfirmDialog, and client auto-select ([#136](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/136)) ([44d934c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/44d934c678c4d7a2eebc996928e2fb37c07d7a8e))
* pre-release update channel + automated pre-releases from main ([#159](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/159)) ([e9306c4](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e9306c4a8ac1aee72be2530697a643b69fb130f6))
* **proxy:** add global and per-server outbound proxy configuration ([#17](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/17)) ([2ede4c8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2ede4c840c0e5a9d9f69af897af8882e40491100))
* redesign README, screenshots, and E2E capture ([#87](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/87)) ([84f15cb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/84f15cb8b805912ca810ad00bff9f819802f4d78))
* **registry:** verify the bundle signature once a registry key is pinned ([#290](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/290)) ([f738812](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/f7388120f81eff3afa98f30f0c29a7146ef0abc7))
* route unified discovery by capability and onboard providers [skip ci] ([fd58f2e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/fd58f2edde7d7c11ac1f29681a27bbc933240c91))
* **selfhosted:** add network bind flags, FreeBSD build support, and multi-arch Docker image ([75c96c7](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/75c96c7948c547932ede40d2f5aaefd5a80aa6e0))
* **servers:** let users sort the installed-servers list ([#246](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/246)) ([e763af5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e763af5bcce5a23712b9449d4c122a4820fbed00))
* **servers:** reuse credential from another install when configuring a new server ([#227](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/227)) ([#297](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/297)) ([95773b2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/95773b2b843dee611a159629e641d9254be8d2b2))
* **spaces:** per-space base directories scope workspace roots to a Space ([#179](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/179)) ([fb825cf](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/fb825cfe66c6f383ea1f52d290a5519a67bffd5f))
* **spaces:** rename a Space from the desktop UI ([#245](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/245)) ([8a4b9c2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/8a4b9c2169af42db39b0774f00b894fc4e79b470))
* Streamable HTTP transport with SSE notifications and E2E tests ([#61](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/61)) ([ca5b0ff](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/ca5b0ffab19aa395a75c5f10a18ab0e6efb1752a))
* support configurable public gateway base URL ([#192](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/192)) ([6f81378](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6f81378384ed37cf254d7b8711199404a848ca3f))
* support default values for input definitions ([#70](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/70)) ([a1d9599](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a1d9599601c212c1b7054fc4c5c76f065e0ea920))
* surface actionable MCP failures and prevent write replay [skip ci] ([da4570e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/da4570e013e66548a71aa904e6b64b8e45bac275))
* sync independent BeaconGW peers and run portable WASI plugins ([2bd822d](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2bd822df568e5b2488fd5b8a5fb1999a0fd638c1))
* **ui:** opencode global connect + client icons ([#184](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/184)) ([669e99f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/669e99f2df3d85bbdd33427f0a96bd8e0048c7c3))
* **ui:** show clients by name and connect Clients → Mapping → FeatureSets ([#238](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/238)) ([f0ae845](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/f0ae8453d0d55858dd47b86eeaec8add3d0aa94d))
* unify authorized MCP catalogs per client and report Code Mode usage [skip ci] ([3083a14](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3083a14352e72c4c2c56c15f1003b601fc67a6b6))
* update logo with bolder strokes and regenerate icons/screenshots ([#71](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/71)) ([68c292c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/68c292c424671edf4a914484a7af570770fac71e))
* workspace-root routing + Tool Optimization ([@mux](https://github.com/mux)) self-management + UI live-sync ([#151](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/151)) ([d614853](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d6148538b6f40644f9367d3c872bc1f4f2f7be63))
* **workspaces:** add Codex to "Connect apps to this folder" ([#236](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/236)) ([226d441](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/226d441ad6ec071da8fcc5da109c9929d903b13e))
* **workspaces:** bulk-clear unmapped folders + clearer approval opt-out ([#172](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/172)) ([09b561c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/09b561c901170cac2c6546ef8680b313f292eee6))
* **workspaces:** setting to disable the new-folder mapping prompt ([#177](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/177)) ([d5df002](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d5df002df03e9b80a0bd780ce9c52fd9e942d02e))


### Bug Fixes

* add Basic auth variant to AuthConfig for bundle deserialization ([#248](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/248)) ([c725645](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c7256457acbd385be3428ff490ad209470e76b84))
* add one-click IDE install for VS Code and Cursor ([#119](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/119)) ([5b280fb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5b280fbfdcd04165827b7662ba6896cea96deb83))
* add projectPath to tauri-action for monorepo support ([0299a23](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0299a23c5f995b4bae670ef709134967a19c6ee3))
* add Windsurf, JetBrains, and Android Studio to quick-connect grid ([#139](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/139)) ([fb58d9c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/fb58d9ce6c46ec1a55356a9fecb35f34ae2b29f6))
* allow process restart after update and detect Homebrew version mismatch ([#134](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/134)) ([ecdbaca](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/ecdbacafaff573f497ce6db8614fa39993a28a32))
* apply idle_timeout_secs changes on config.toml reload ([#24](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/24)) ([8efb34b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/8efb34bda18d06485f39e24b15c9ca7dd0301773))
* avoid synthetic connecting state for enabled servers ([#196](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/196)) ([80045c6](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/80045c61e9ea2e92a035ab59f6d0adbad33175e0))
* **build:** isolate Cargo registry and target caches by architecture ([c1d86c8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c1d86c8f2c844747ec311a88b015cf742313b609))
* **ci:** pin ubuntu-24.04 for E2E jobs and satisfy Rust 1.100 clippy ([#307](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/307)) ([dcbfa0d](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/dcbfa0d850d2b2b88722f5cf007e18fcb8b21971))
* Claude client icon resolving ([#68](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/68)) ([c54128e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c54128e0fbff96bd110de4e4dea45580dfad224c))
* cold-start pool eviction race and approval UI UX ([#22](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/22)) ([d7cba8f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d7cba8fa3c40ad7128d93840c49fb0f6030251e5))
* comprehensive security, reliability, and edge-case hardening ([353a62c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/353a62ce1a6b8b7c5b1b2e1b440068e883a0f7cf))
* comprehensive security, reliability, and edge-case hardening across gateway, daemon, wasm, storage, CLI, and deploy ([5d68999](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5d68999d2b5ab1b537c62b547c72cc9e9f9e0945))
* **console:** render Clients when the optional client policy is null ([95c9714](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/95c97147d85375fa96bd54bac76784f4e85c620e))
* **console:** send the accepted session approval decision ([21ede5b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/21ede5bd0aeaf84f471aad1b346f00f0854aeeeb))
* **console:** send the accepted session approval decision ([737da79](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/737da798761144be79c63a5e4de6676d7e61dc90))
* **daemon,cli:** keep secrets off the control socket and confirm imports ([#274](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/274)) ([5134325](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/51343251bae7174f63a665da47300b700e9f13f1))
* **daemon:** keep imported env and header values out of the Space file ([#289](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/289)) ([df8fb6f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/df8fb6fddc44dbe135d1bf6d31112233335eb234))
* debounce analytics search tracking to capture final query ([#132](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/132)) ([0f17ddb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0f17ddb768b5d309a3a73cc6df492f656e205f69))
* **deps:** resolve 4 transitive security advisories failing Dependabot ([#174](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/174)) ([eb32289](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/eb32289ca7f309c52223f17cf3a1e1c0f0a61d7c))
* **deps:** security updates within current major versions ([#258](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/258)) ([60369ac](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/60369acb1a7f097d58e564547f9c2d22b57e76e1))
* **deps:** upgrade rmcp to 3.12, process-wrap to 11, and rustls to 0.23.48 ([#260](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/260)) ([bb065e2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/bb065e2622eda7593a0f67d4d4bb1b0828ff6665))
* **desktop:** don't follow symlinks when writing workspace app configs ([#271](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/271)) ([6920eb6](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6920eb641c9f4371f17ce5f6d9d89058c85c458b))
* **desktop:** lock down what the app window can load ([#263](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/263)) ([338994c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/338994cad91727ae06710d425490ef77c4baf0f0))
* detect OAuth requirement from unexpected content-type responses ([#128](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/128)) ([d894d17](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d894d17c7c4c5841b7eb39dc1d7068dbcb447656))
* don't pass APPLE_CERTIFICATE to tauri-action ([1943134](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/19431347c63eba3ed00b408d3e6c044bd3ac8a9c))
* e2e flaky fix ([#75](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/75)) ([d8e28f8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d8e28f8fd7a6ab50d3a12d766b970d482ae2fbe2))
* enable createUpdaterArtifacts for updater signatures ([c620e56](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c620e56f9cae7cea4b7682ff49be37da3d1f670e))
* filter invalid DCR redirect URIs ([#193](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/193)) ([187b57c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/187b57c31f68519dd536ee8e576cbae0b9a2cf08))
* Fix refresh token issue ([#69](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/69)) ([0eba047](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0eba047922d3313121b5dd89e62f8b6aae9fe1db))
* **gateway:** advertise the loopback name the client used ([#314](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/314)) ([852faa2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/852faa2f63228fbaf1b5bc740ab5eeba42e9612e))
* **gateway:** bound response body logging, offload API key SQLite, recover poisoned locks, and add tool annotations ([#3](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/3)) ([2f16447](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2f16447c29075dec0ce02cadad083de16915eabd))
* **gateway:** cap what one MCP server can list and coalesce its change notifications ([#281](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/281)) ([319371c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/319371ce251d86792beba9cac1967c5fc2f649ad))
* **gateway:** keep each connection inside the Spaces it may use ([#266](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/266)) ([abac3d0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/abac3d0caff4f058f4dc50f656154fa349dddbfc))
* **gateway:** keep web pages off the HTTP API and limit metadata fetches ([#262](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/262)) ([42bb0bd](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/42bb0bdb78c28a05bc46389642e477cd306a147c))
* **gateway:** preserve structured tool results ([#206](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/206)) ([6bd8220](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6bd822063dc11ff00bf90af18e6d426e37abb84e))
* **gateway:** restore disabled auth on auto-start ([#205](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/205)) ([460da1f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/460da1f2b81cb9aad403392d32d3caa2856b8a92))
* **gateway:** ride out self-update port race + clearer update restart UX ([#173](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/173)) ([6868992](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6868992faeb77c8fe32ad7c996b2d196ca586002))
* **gateway:** scrub a stdio server's own secrets from its stderr log ([#280](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/280)) ([459304e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/459304ec7a63d15a8908869cbd4ebbfab6a6dc60))
* **gateway:** stop stdio servers' children with them and cap inputs ([#275](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/275)) ([c57bb1a](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c57bb1a9ea1a90f0e841331ce7d4dd03a436947a))
* **gateway:** truly no-auth when inbound auth is disabled (no OAuth advertising) ([#187](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/187)) ([3e617fd](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3e617fd876360f097fbffa96e21ce1fb90013fea))
* gracefully handle invalid Apple certificate in release builds ([bb4221f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/bb4221f9e4a47ff7fad041b13e432a2ed55e1f96))
* **headless:** keep routes current and add checked macOS background updates ([1654638](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/1654638b3e1fe1f9a202b92bad2d472e05cc2588))
* keep OAuthRequired instances in PoolService for post-OAuth reconnect ([#23](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/23)) ([3f9462e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3f9462ecb7d2a11a386d41a2db0bcbfc45789786))
* **linux:** fall back to Mesa software rendering when the GPU can't start EGL ([#240](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/240)) ([076f8bb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/076f8bbb0968f760b955699be7b5350cafa9a2cb))
* **logs:** read server logs from the Space being viewed ([#251](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/251)) ([603b317](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/603b3174770798022dd31bb9059220b2a3eb5b2e))
* make feature discovery capability-aware and bounded ([#194](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/194)) ([c2a1569](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c2a156974004e113b4368dada41411e61c8205f1))
* **meta-tools:** show what an approval changes and apply only that ([#270](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/270)) ([4d49f51](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4d49f51cfb89fe6fd718299f34efdfd8c97a9b66))
* never leave inbound auth off on an exposed gateway ([#267](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/267)) ([3a320f8](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3a320f847796b1ae7a9273cd2da62c88d3b30909))
* **oauth:** DCR skip-invalid redirect URIs + drop duplicate RFC 8707 resource param ([#158](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/158)) ([661f162](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/661f1620105803acfe07087e997a1d4d00aa77d5))
* **oauth:** de-duplicate deep-link handling + quiet status-poll log ([#189](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/189)) ([9dd7b58](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/9dd7b58a23cef1f7f6a5ce53cab20750270c1a26))
* **oauth:** keep consent redirects to app and web callbacks ([#264](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/264)) ([3e9c134](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3e9c134b08b726aa1de8c6c2d1a065b4dc4ce4ac))
* **oauth:** keep consent requests and authorization codes apart ([#259](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/259)) ([84abdf9](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/84abdf9e638a1bd081910d6b163cd99dd36da3a3))
* **oauth:** only follow https endpoints from MCP server metadata ([#268](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/268)) ([b6a7cff](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b6a7cffb20d9b2b666bcc153515fb28c46946c23))
* **oauth:** remove credential caching to enable automatic token refresh ([#33](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/33)) ([f398cfa](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/f398cfad7f1f92956f528b5e4640049de77b5ac3))
* **oauth:** rotate inbound refresh tokens and revoke a family on reuse ([#283](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/283)) ([081c1a1](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/081c1a115609cb1897cba84e45ed61b33a2a1ee7))
* **oauth:** tighten tokens, registration and errors on the inbound server ([#261](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/261)) ([4f543ab](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4f543abc2e8292a83ce75d42a5722692f0555374))
* **peers:** hash logical converged state without volatile timestamps ([cbe0abf](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/cbe0abffebe7ed0370bafaeeb0af799cb6db16fb))
* **peers:** preserve headless.* app_settings keys for existing peer state ([a66b336](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a66b3365df3d02dc8c92b3cec6feaf1c046166af))
* **peers:** preserve headless.* app_settings keys for existing peer state ([e2bb0e7](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e2bb0e7239d4a7f1d001212637b570aa82906b1c))
* preserve OAuth credentials and tool discovery across idle eviction [skip ci] ([aeb4d13](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/aeb4d13d56cfef52c95679bf4dc774b1c7dbe49b))
* **proxy:** propagate direct override and apply proxy config to JWKS and WASI HTTP clients ([#18](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/18)) ([5e143bc](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5e143bc2cde35c2e2247e087367558bce082a4e3))
* regenerate ICO with proper sizes & increase connection timeout ([#123](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/123)) ([2d88b25](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2d88b259e9ca1bbc1ac57405854d732d8437cce3))
* **registry:** show what a server runs and never auto-run the live registry ([#277](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/277)) ([b632141](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b632141f87b2524c180b5037533c0c78989dff95))
* **release:** avoid SIGPIPE when extracting changelog section ([#309](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/309)) ([30860d0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/30860d0046017d557f75fe61b0de8dc90a892651))
* **release:** keep Cargo.lock in step with release versions ([#247](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/247)) ([3fc01f4](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/3fc01f4d921c19daab949b77ad6bb97ad10d7d33))
* remove notarization env vars from tauri-action ([31ed4ed](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/31ed4ed7a1aa8b14bb6f403939fa62652a1579d3))
* render server icon URLs as images instead of raw text ([#57](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/57)) ([5a94708](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/5a94708dcddd47c26183bd18c6abd348c91f976c))
* replace deprecated macos-13 runner with macos-latest ([92ad770](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/92ad7702d2cada69df46c3a221bc2101caf17a20))
* resolve npx/node PATH on macOS GUI apps ([#113](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/113)) ([98c013d](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/98c013d4e6955e678949df6068c038e1b8cf00fc))
* restore titlebar drag region without breaking controls ([#197](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/197)) ([47c787c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/47c787cf95b1c36e99673596170666252c59f114))
* **routing:** retry only real auth failures and refuse ambiguous names ([#269](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/269)) ([44f3632](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/44f36325bf3c5ec9195d8d49750a380711e7b812))
* **runtime:** never replace the master key the data is encrypted with ([#273](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/273)) ([4fd5944](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4fd5944e8d949de3bd33bf1c1ea020ec9eb57912))
* **runtime:** owner-only data directory and quieter, redacted logs ([#272](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/272)) ([de3e490](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/de3e490b5c54f9853448ed1bb327690946f78f4e))
* **search:** unwrap OmniSearch results and allow selecting active providers ([6bb62da](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/6bb62da5342477732662020c968d2ecaed23a26c))
* **servers:** pin config-modal footer ([#163](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/163)) + silent Windows updates ([#165](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/165)) ([0ddbdb5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0ddbdb59c7229f8bd9dd0a4875216af5ab8977af))
* skip Apple certificate in tauri-action when import fails ([968d4b9](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/968d4b90b09bffc9a2432a32f2318ffde3facb88))
* **spaces:** clearer base-directories UX ([#180](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/180)) ([4a69908](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/4a699085087b775439180ace2467cda708b26fc3))
* stdio enable error UI state ([#104](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/104)) ([b4598e6](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b4598e60e12d3389717fc2252bac8eb29e96f9c9))
* **storage:** bind stored ciphertexts to their row ([#285](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/285)) ([97724f0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/97724f095222163707054ae876f02295f4b49697))
* **storage:** drop a deleted FeatureSet from workspace bindings ([#186](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/186)) ([5598451](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/559845193aae3bc5bffff1e41758ffce1c083625))
* **storage:** encrypt server env, header and argument overrides at rest ([#276](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/276)) ([dfa19aa](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/dfa19aaf9a7dc46bd45da8092fb98c97cc7e5e46))
* **storage:** encrypt the Secret Service session that carries the master key ([#288](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/288)) ([f84fe54](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/f84fe5413cdf1210462249f3c409fa513a3bc272))
* **storage:** erase deleted credentials and describe the crypto as it is ([#278](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/278)) ([61f77fe](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/61f77fe14e8d84124c05320164282da7b96a0f29))
* **storage:** purge orphaned feature_set_members after the refactor (migration 017) ([#167](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/167)) ([b90b05c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b90b05c038d9d1bc8fae395e83e0e8db713d3e3f))
* suppress console window for stdio MCP servers on Windows ([#59](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/59)) ([98f862c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/98f862cae83f24c4397fe8e6204215c68b0baf92))
* sync custom server config saves immediately ([#195](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/195)) ([536a4ce](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/536a4ceb7e4ad32549f870145557d00fe790cb2e))
* taskbar icon visibility ([#83](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/83)) ([400c4bc](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/400c4bcce315bc7354dacb40b1cfa95a51e0edd3))
* **ui:** scroll-to + flash the target Settings section on every redirect ([#190](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/190)) ([e032c9b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e032c9bc2e5a99ea64df4a4af215c5a29153af52))
* **ui:** show official opencode logo in the Apps tab ([#185](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/185)) ([608a841](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/608a841b1b0d058e055ff2ff0ba6cc37ed921a33))
* Update screenshots and Logo ([#56](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/56)) ([e6fb736](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/e6fb736ca7a79c13f227cdb470e735df447ea7cd))
* **updater:** build in the macOS cache directory to support native dependencies ([d3f979e](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/d3f979ea192310f3538b08350440b069efce6a50))
* **updater:** pin fork builds and make the headless update repository configurable ([b9fe46c](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b9fe46ce02f0f35a3785faf45a1b18ab2fd05aae))
* ux improvements and fixes ([#42](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/42)) ([fa52576](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/fa52576fc79102af992f71ef059f8f7eb937a23d))
* version display & update check ([#117](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/117)) ([b40c59b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b40c59bfb7b9ec19be8848abe04e38ba6fed1422))
* **windows:** terminate gateway child process trees on exit ([#229](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/229)) ([473e8dc](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/473e8dcdb77851272873696c9991ca0ecf82b42f))
* wire up HTTP definition headers orthogonally from auth ([#125](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/125)) ([04380e0](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/04380e0979ab428351185d381001d209e6a4993b))
* **workspaces:** don't raise the window when "Ask to map new folders" is off ([#294](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/294)) ([2e6a5b9](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/2e6a5b925eb4b2df1ffb292b1216101aef872f0c))


### Refactoring

* remove Password and Textarea from InputType enum ([#122](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/122)) ([bd06386](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/bd06386e04020da381135761a631ab38543ae414))


### Documentation

* add comprehensive light-theme screenshots for all features ([#47](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/47)) ([cefa644](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/cefa644daad6c23640db6bc767eb1dd0e43199f0))
* add Discord community link to README ([#149](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/149)) ([c32f78f](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/c32f78f7143177589ea96b4e33170f49cc343b30))
* add installable SKILL.md ([#2](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/2)) ([0bd9471](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/0bd94713aa2920a233ead39c8d7acf1d87eeb447))
* add mcpmux.com links and download references to README ([#64](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/64)) ([04ab100](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/04ab1006d68860ff6f347ef6cd68dd3d678c3352))
* add user guide with screenshots ([#130](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/130)) ([a97a133](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/a97a1333520fc1ac54f061344970cf493807ca87))
* add user guide with screenshots ([#131](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/131)) ([ee28e8b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/ee28e8be432d2b1532f3f98067ba9004c4a18374))
* add Workspaces and Tool Optimization guides ([#164](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/164)) ([25a6fbb](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/25a6fbb94d3efcbd0cd5a714ac452c5e61608250))
* complete the getting-started flow + workspace-driven routing ([#166](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/166)) ([92f8ac2](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/92f8ac2f053e27b4a1aec222eea7ff3f9986559c))
* comprehensive README rewrite with features, security, and archi… ([#44](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/44)) ([243d3a3](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/243d3a369f34cfb02c5e82085e90c68e5bed963d))
* improve README first impression with problem/fix diagrams ([#109](https://github.com/hongkongkiwi-ai-lab/beacongateway/issues/109)) ([b15482b](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/b15482b32a016e3ca92753f26212f5827f744903))
* refresh the Beacon Gateway README [skip ci] ([bc8d0f5](https://github.com/hongkongkiwi-ai-lab/beacongateway/commit/bc8d0f5cf81b3cafe97c778599764a8ce58dd639))

## [0.7.0](https://github.com/beacongw/mcp-mux/compare/v0.6.0...v0.7.0) (2026-10-07)


### Features

* **servers:** let users sort the installed-servers list ([#246](https://github.com/beacongw/mcp-mux/issues/246)) ([e763af5](https://github.com/beacongw/mcp-mux/commit/e763af5bcce5a23712b9449d4c122a4820fbed00))
* **spaces:** rename a Space from the desktop UI ([#245](https://github.com/beacongw/mcp-mux/issues/245)) ([8a4b9c2](https://github.com/beacongw/mcp-mux/commit/8a4b9c2169af42db39b0774f00b894fc4e79b470))


### Bug Fixes

* add Basic auth variant to AuthConfig for bundle deserialization ([#248](https://github.com/beacongw/mcp-mux/issues/248)) ([c725645](https://github.com/beacongw/mcp-mux/commit/c7256457acbd385be3428ff490ad209470e76b84))
* **release:** keep Cargo.lock in step with release versions ([#247](https://github.com/beacongw/mcp-mux/issues/247)) ([3fc01f4](https://github.com/beacongw/mcp-mux/commit/3fc01f4d921c19daab949b77ad6bb97ad10d7d33))

## [0.6.0](https://github.com/beacongw/mcp-mux/compare/v0.5.0...v0.6.0) (2026-10-06)


### Features

* API-key inbound auth for headless/remote MCP clients (P1/3) ([#201](https://github.com/beacongw/mcp-mux/issues/201)) ([4b5a9bc](https://github.com/beacongw/mcp-mux/commit/4b5a9bcc73bc301ee7b9591079d7b1166049177a))
* **gateway:** optional network access — bind 0.0.0.0 for LAN sharing ([#200](https://github.com/beacongw/mcp-mux/issues/200)) ([9e481e7](https://github.com/beacongw/mcp-mux/commit/9e481e71b5857d9f67b62a811694034bed3a4400))
* generalized client→Space/FeatureSet mappings + lock-confine (P2/3) ([#202](https://github.com/beacongw/mcp-mux/issues/202)) ([2913ecb](https://github.com/beacongw/mcp-mux/commit/2913ecb8098044734ea7ee105533d97834f6c956))
* **headless:** add beacongw-runtime, beacongw-server daemon and read-only CLI ([#231](https://github.com/beacongw/mcp-mux/issues/231)) ([5d1f34c](https://github.com/beacongw/mcp-mux/commit/5d1f34ca0d0f4c06635c55c16d60ebd3d52dd602))
* Mapping/Clients rename + non-localhost consent note (P3/3) ([#203](https://github.com/beacongw/mcp-mux/issues/203)) ([87df4a2](https://github.com/beacongw/mcp-mux/commit/87df4a26fb13e159c09ea8d920c3ce01050c7488))
* **oauth:** identify Beacon Gateway with a Client ID Metadata Document for outbound OAuth ([#235](https://github.com/beacongw/mcp-mux/issues/235)) ([744a47a](https://github.com/beacongw/mcp-mux/commit/744a47a343a767e2e13995c75439402764dc1185))
* **onboarding:** install, connect, use — auto Starter, auth off on loopback, browser block, [@mux](https://github.com/mux) showcase ([#243](https://github.com/beacongw/mcp-mux/issues/243)) ([2f153a3](https://github.com/beacongw/mcp-mux/commit/2f153a3248fe907835cbe2f1832994fa8bedfa6b))
* support configurable public gateway base URL ([#192](https://github.com/beacongw/mcp-mux/issues/192)) ([6f81378](https://github.com/beacongw/mcp-mux/commit/6f81378384ed37cf254d7b8711199404a848ca3f))
* **ui:** show clients by name and connect Clients → Mapping → FeatureSets ([#238](https://github.com/beacongw/mcp-mux/issues/238)) ([f0ae845](https://github.com/beacongw/mcp-mux/commit/f0ae8453d0d55858dd47b86eeaec8add3d0aa94d))
* **workspaces:** add Codex to "Connect apps to this folder" ([#236](https://github.com/beacongw/mcp-mux/issues/236)) ([226d441](https://github.com/beacongw/mcp-mux/commit/226d441ad6ec071da8fcc5da109c9929d903b13e))


### Bug Fixes

* avoid synthetic connecting state for enabled servers ([#196](https://github.com/beacongw/mcp-mux/issues/196)) ([80045c6](https://github.com/beacongw/mcp-mux/commit/80045c61e9ea2e92a035ab59f6d0adbad33175e0))
* filter invalid DCR redirect URIs ([#193](https://github.com/beacongw/mcp-mux/issues/193)) ([187b57c](https://github.com/beacongw/mcp-mux/commit/187b57c31f68519dd536ee8e576cbae0b9a2cf08))
* **gateway:** preserve structured tool results ([#206](https://github.com/beacongw/mcp-mux/issues/206)) ([6bd8220](https://github.com/beacongw/mcp-mux/commit/6bd822063dc11ff00bf90af18e6d426e37abb84e))
* **gateway:** restore disabled auth on auto-start ([#205](https://github.com/beacongw/mcp-mux/issues/205)) ([460da1f](https://github.com/beacongw/mcp-mux/commit/460da1f2b81cb9aad403392d32d3caa2856b8a92))
* **linux:** fall back to Mesa software rendering when the GPU can't start EGL ([#240](https://github.com/beacongw/mcp-mux/issues/240)) ([076f8bb](https://github.com/beacongw/mcp-mux/commit/076f8bbb0968f760b955699be7b5350cafa9a2cb))
* make feature discovery capability-aware and bounded ([#194](https://github.com/beacongw/mcp-mux/issues/194)) ([c2a1569](https://github.com/beacongw/mcp-mux/commit/c2a156974004e113b4368dada41411e61c8205f1))
* restore titlebar drag region without breaking controls ([#197](https://github.com/beacongw/mcp-mux/issues/197)) ([47c787c](https://github.com/beacongw/mcp-mux/commit/47c787cf95b1c36e99673596170666252c59f114))
* sync custom server config saves immediately ([#195](https://github.com/beacongw/mcp-mux/issues/195)) ([536a4ce](https://github.com/beacongw/mcp-mux/commit/536a4ceb7e4ad32549f870145557d00fe790cb2e))
* **windows:** terminate gateway child process trees on exit ([#229](https://github.com/beacongw/mcp-mux/issues/229)) ([473e8dc](https://github.com/beacongw/mcp-mux/commit/473e8dcdb77851272873696c9991ca0ecf82b42f))

## [0.5.0](https://github.com/beacongw/mcp-mux/compare/v0.4.0...v0.5.0) (2026-06-25)


### Features

* per-workspace routing via X-Mcpmux-Workspace header + guided folder setup ([#182](https://github.com/beacongw/mcp-mux/issues/182)) ([e2ec055](https://github.com/beacongw/mcp-mux/commit/e2ec0558eada73407addc57902d9f13763cc8aec))
* **ui:** opencode global connect + client icons ([#184](https://github.com/beacongw/mcp-mux/issues/184)) ([669e99f](https://github.com/beacongw/mcp-mux/commit/669e99f2df3d85bbdd33427f0a96bd8e0048c7c3))


### Bug Fixes

* **gateway:** truly no-auth when inbound auth is disabled (no OAuth advertising) ([#187](https://github.com/beacongw/mcp-mux/issues/187)) ([3e617fd](https://github.com/beacongw/mcp-mux/commit/3e617fd876360f097fbffa96e21ce1fb90013fea))
* **oauth:** de-duplicate deep-link handling + quiet status-poll log ([#189](https://github.com/beacongw/mcp-mux/issues/189)) ([9dd7b58](https://github.com/beacongw/mcp-mux/commit/9dd7b58a23cef1f7f6a5ce53cab20750270c1a26))
* **storage:** drop a deleted FeatureSet from workspace bindings ([#186](https://github.com/beacongw/mcp-mux/issues/186)) ([5598451](https://github.com/beacongw/mcp-mux/commit/559845193aae3bc5bffff1e41758ffce1c083625))
* **ui:** scroll-to + flash the target Settings section on every redirect ([#190](https://github.com/beacongw/mcp-mux/issues/190)) ([e032c9b](https://github.com/beacongw/mcp-mux/commit/e032c9bc2e5a99ea64df4a4af215c5a29153af52))
* **ui:** show official opencode logo in the Apps tab ([#185](https://github.com/beacongw/mcp-mux/issues/185)) ([608a841](https://github.com/beacongw/mcp-mux/commit/608a841b1b0d058e055ff2ff0ba6cc37ed921a33))

## [0.4.0](https://github.com/beacongw/mcp-mux/compare/v0.3.0...v0.4.0) (2026-06-19)


### Features

* [@mux](https://github.com/mux) UX + Windows updater fix + minimal-first optimization ([#171](https://github.com/beacongw/mcp-mux/issues/171)) ([a215012](https://github.com/beacongw/mcp-mux/commit/a215012ccd37388ffc6d802452e2fe03c9ce1ea5))
* **featureset:** protect Starter from deletion + clarify mapping popup ([#176](https://github.com/beacongw/mcp-mux/issues/176)) ([163ee0b](https://github.com/beacongw/mcp-mux/commit/163ee0b0ef0ac0166be0ecf9e2f8bad1612dfad3))
* **gateway:** default FeatureSet for unmapped roots + Mapped workspaces filter ([#175](https://github.com/beacongw/mcp-mux/issues/175)) ([7fc50a0](https://github.com/beacongw/mcp-mux/commit/7fc50a00923f74f752e5c279f60e232c1865c3e5))
* pre-release update channel + automated pre-releases from main ([#159](https://github.com/beacongw/mcp-mux/issues/159)) ([e9306c4](https://github.com/beacongw/mcp-mux/commit/e9306c4a8ac1aee72be2530697a643b69fb130f6))
* **spaces:** per-space base directories scope workspace roots to a Space ([#179](https://github.com/beacongw/mcp-mux/issues/179)) ([fb825cf](https://github.com/beacongw/mcp-mux/commit/fb825cfe66c6f383ea1f52d290a5519a67bffd5f))
* workspace-root routing + Tool Optimization ([@mux](https://github.com/mux)) self-management + UI live-sync ([#151](https://github.com/beacongw/mcp-mux/issues/151)) ([d614853](https://github.com/beacongw/mcp-mux/commit/d6148538b6f40644f9367d3c872bc1f4f2f7be63))
* **workspaces:** bulk-clear unmapped folders + clearer approval opt-out ([#172](https://github.com/beacongw/mcp-mux/issues/172)) ([09b561c](https://github.com/beacongw/mcp-mux/commit/09b561c901170cac2c6546ef8680b313f292eee6))
* **workspaces:** setting to disable the new-folder mapping prompt ([#177](https://github.com/beacongw/mcp-mux/issues/177)) ([d5df002](https://github.com/beacongw/mcp-mux/commit/d5df002df03e9b80a0bd780ce9c52fd9e942d02e))


### Bug Fixes

* add Windsurf, JetBrains, and Android Studio to quick-connect grid ([#139](https://github.com/beacongw/mcp-mux/issues/139)) ([fb58d9c](https://github.com/beacongw/mcp-mux/commit/fb58d9ce6c46ec1a55356a9fecb35f34ae2b29f6))
* **deps:** resolve 4 transitive security advisories failing Dependabot ([#174](https://github.com/beacongw/mcp-mux/issues/174)) ([eb32289](https://github.com/beacongw/mcp-mux/commit/eb32289ca7f309c52223f17cf3a1e1c0f0a61d7c))
* **gateway:** ride out self-update port race + clearer update restart UX ([#173](https://github.com/beacongw/mcp-mux/issues/173)) ([6868992](https://github.com/beacongw/mcp-mux/commit/6868992faeb77c8fe32ad7c996b2d196ca586002))
* **oauth:** DCR skip-invalid redirect URIs + drop duplicate RFC 8707 resource param ([#158](https://github.com/beacongw/mcp-mux/issues/158)) ([661f162](https://github.com/beacongw/mcp-mux/commit/661f1620105803acfe07087e997a1d4d00aa77d5))
* **servers:** pin config-modal footer ([#163](https://github.com/beacongw/mcp-mux/issues/163)) + silent Windows updates ([#165](https://github.com/beacongw/mcp-mux/issues/165)) ([0ddbdb5](https://github.com/beacongw/mcp-mux/commit/0ddbdb59c7229f8bd9dd0a4875216af5ab8977af))
* **spaces:** clearer base-directories UX ([#180](https://github.com/beacongw/mcp-mux/issues/180)) ([4a69908](https://github.com/beacongw/mcp-mux/commit/4a699085087b775439180ace2467cda708b26fc3))
* **storage:** purge orphaned feature_set_members after the refactor (migration 017) ([#167](https://github.com/beacongw/mcp-mux/issues/167)) ([b90b05c](https://github.com/beacongw/mcp-mux/commit/b90b05c038d9d1bc8fae395e83e0e8db713d3e3f))


### Documentation

* add Discord community link to README ([#149](https://github.com/beacongw/mcp-mux/issues/149)) ([c32f78f](https://github.com/beacongw/mcp-mux/commit/c32f78f7143177589ea96b4e33170f49cc343b30))
* add Workspaces and Tool Optimization guides ([#164](https://github.com/beacongw/mcp-mux/issues/164)) ([25a6fbb](https://github.com/beacongw/mcp-mux/commit/25a6fbb94d3efcbd0cd5a714ac452c5e61608250))
* complete the getting-started flow + workspace-driven routing ([#166](https://github.com/beacongw/mcp-mux/issues/166)) ([92f8ac2](https://github.com/beacongw/mcp-mux/commit/92f8ac2f053e27b4a1aec222eea7ff3f9986559c))

## [0.3.0](https://github.com/beacongw/mcp-mux/compare/v0.2.3...v0.3.0) (2026-02-25)


### Features

* post-action UX guidance, ConfirmDialog, and client auto-select ([#136](https://github.com/beacongw/mcp-mux/issues/136)) ([44d934c](https://github.com/beacongw/mcp-mux/commit/44d934c678c4d7a2eebc996928e2fb37c07d7a8e))

## [0.2.3](https://github.com/beacongw/mcp-mux/compare/v0.2.2...v0.2.3) (2026-02-21)


### Bug Fixes

* allow process restart after update and detect Homebrew version mismatch ([#134](https://github.com/beacongw/mcp-mux/issues/134)) ([ecdbaca](https://github.com/beacongw/mcp-mux/commit/ecdbacafaff573f497ce6db8614fa39993a28a32))
* debounce analytics search tracking to capture final query ([#132](https://github.com/beacongw/mcp-mux/issues/132)) ([0f17ddb](https://github.com/beacongw/mcp-mux/commit/0f17ddb768b5d309a3a73cc6df492f656e205f69))

## [0.2.2](https://github.com/beacongw/mcp-mux/compare/v0.2.1...v0.2.2) (2026-02-20)


### Bug Fixes

* detect OAuth requirement from unexpected content-type responses ([#128](https://github.com/beacongw/mcp-mux/issues/128)) ([d894d17](https://github.com/beacongw/mcp-mux/commit/d894d17c7c4c5841b7eb39dc1d7068dbcb447656))
* wire up HTTP definition headers orthogonally from auth ([#125](https://github.com/beacongw/mcp-mux/issues/125)) ([04380e0](https://github.com/beacongw/mcp-mux/commit/04380e0979ab428351185d381001d209e6a4993b))


### Documentation

* add user guide with screenshots ([#130](https://github.com/beacongw/mcp-mux/issues/130)) ([a97a133](https://github.com/beacongw/mcp-mux/commit/a97a1333520fc1ac54f061344970cf493807ca87))
* add user guide with screenshots ([#131](https://github.com/beacongw/mcp-mux/issues/131)) ([ee28e8b](https://github.com/beacongw/mcp-mux/commit/ee28e8be432d2b1532f3f98067ba9004c4a18374))

## [0.2.1](https://github.com/beacongw/mcp-mux/compare/v0.2.0...v0.2.1) (2026-02-19)


### Bug Fixes

* regenerate ICO with proper sizes & increase connection timeout ([#123](https://github.com/beacongw/mcp-mux/issues/123)) ([2d88b25](https://github.com/beacongw/mcp-mux/commit/2d88b259e9ca1bbc1ac57405854d732d8437cce3))


### Refactoring

* remove Password and Textarea from InputType enum ([#122](https://github.com/beacongw/mcp-mux/issues/122)) ([bd06386](https://github.com/beacongw/mcp-mux/commit/bd06386e04020da381135761a631ab38543ae414))

## [0.2.0](https://github.com/beacongw/mcp-mux/compare/v0.1.2...v0.2.0) (2026-02-18)


### Features

* add select, file_path, and directory_path input types ([#121](https://github.com/beacongw/mcp-mux/issues/121)) ([942ee1a](https://github.com/beacongw/mcp-mux/commit/942ee1ae88f60aa1454bc97cec3839bcacf74454))


### Bug Fixes

* add one-click IDE install for VS Code and Cursor ([#119](https://github.com/beacongw/mcp-mux/issues/119)) ([5b280fb](https://github.com/beacongw/mcp-mux/commit/5b280fbfdcd04165827b7662ba6896cea96deb83))
* version display & update check ([#117](https://github.com/beacongw/mcp-mux/issues/117)) ([b40c59b](https://github.com/beacongw/mcp-mux/commit/b40c59bfb7b9ec19be8848abe04e38ba6fed1422))

## [0.1.2](https://github.com/beacongw/mcp-mux/compare/v0.1.1...v0.1.2) (2026-02-18)


### Bug Fixes

* resolve npx/node PATH on macOS GUI apps ([#113](https://github.com/beacongw/mcp-mux/issues/113)) ([98c013d](https://github.com/beacongw/mcp-mux/commit/98c013d4e6955e678949df6068c038e1b8cf00fc))


### Documentation

* improve README first impression with problem/fix diagrams ([#109](https://github.com/beacongw/mcp-mux/issues/109)) ([b15482b](https://github.com/beacongw/mcp-mux/commit/b15482b32a016e3ca92753f26212f5827f744903))

## [0.1.1](https://github.com/beacongw/mcp-mux/compare/v0.1.0...v0.1.1) (2026-02-16)


### Bug Fixes

* file-based keychain fallback for headless Linux/WSL ([#103](https://github.com/beacongw/mcp-mux/issues/103)) ([9b60e0b](https://github.com/beacongw/mcp-mux/commit/9b60e0bbe47a2318e7352efd3ba8b1888f393f38))
* stdio enable error UI state ([#104](https://github.com/beacongw/mcp-mux/issues/104)) ([b4598e6](https://github.com/beacongw/mcp-mux/commit/b4598e60e12d3389717fc2252bac8eb29e96f9c9))

## [0.1.0](https://github.com/beacongw/mcp-mux/compare/v0.0.1...v0.1.0) (2026-02-16)

First public release of Beacon Gateway — the unified MCP gateway and manager for AI clients.

### Features

* Unified MCP gateway — configure servers once, connect every AI client through a single endpoint
* Encrypted credential storage via OS keychain (DPAPI, Keychain, Secret Service) with AES-256-GCM field-level encryption
* Spaces for organizing servers into workspaces with per-client access key authentication
* FeatureSet filtering — fine-grained control over tools, resources, and prompts per client
* OAuth 2.1 + PKCE with automatic token refresh for OAuth-enabled MCP servers
* Server discovery — browse and install from the community registry at beacongateway.dev
* Streamable HTTP transport with SSE notifications
* Stdio transport with platform-specific process isolation
* Server connection logging with MCP protocol notifications and stderr capture
* Custom server configuration fields — environment variables, arguments, and headers
* Default values for server input definitions
* Beacon Gateway-branded OAuth authorization pages
* System tray with autostart on login
* Built-in auto-updater with signed releases
* Cross-platform installers — Windows (NSIS), macOS (DMG via Homebrew), Linux (APT + AppImage + .deb)
