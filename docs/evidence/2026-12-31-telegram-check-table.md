## The bot's token check next to the program's, at block 150016550

Made by `node apps/telegram/tools/compare.mjs` on 2026-12-30 20:55 UTC, against the public service of Robinhood Chain. "Program" is `langrad token check 0x… --block 150016550 --json` built from this branch (crates/tokens); "Bot" is `apps/telegram/src/token.js`. Every field of the report and of the checks is compared; numbers count as the same when they are the same number. A token that both refuse counts as one field, the reason.

**12 of 12 tokens: every field the same. 0 with differences.** 2 of the 12 are refused by both checks, with the same words, and so have no numbers to compare; 10 were added up by both.

| Token | Contract | Transfers | Fields | Different | Program took | Bot took |
|---|---|---|---|---|---|---|
| GRAD | `0xfefc6652b039fe99046fc07ef1b7b6de9b99e883` | 280 | 135 | 0 | 14.5 s | 8.4 s |
| PONS | `0x39dbed3a2bd333467115de45665cc57f813c4571` | refused | 1 | 0 | 89.1 s | 108.3 s |
| WETH | `0x0bd7d308f8e1639fab988df18a8011f41eacad73` | refused | 1 | 0 | 85.3 s | 62.0 s |
| launch 1 | `0xd2c874fae83627fd5ef712cd6df7d1556ecd7e55` | 277 | 92 | 0 | 11.0 s | 8.5 s |
| launch 2 | `0x0f189eac2a691b20d248fe36e7d1b72d9c0a9715` | 234 | 92 | 0 | 10.0 s | 10.4 s |
| launch 3 | `0x08c1e8c8548a78251635d3c6c3f6a4760021b029` | 97 | 71 | 0 | 8.9 s | 8.0 s |
| launch 4 | `0x9c8a8dcddcb8606c2558463201532a750b785e4c` | 86 | 68 | 0 | 9.8 s | 7.8 s |
| launch 5 | `0x1e042f14658677b33098c9fd5731c2442352cda5` | 60 | 80 | 0 | 9.2 s | 8.1 s |
| launch 6 | `0xc852475767c138c594f3180f346b6ea7f277e4a2` | 35 | 71 | 0 | 7.8 s | 8.1 s |
| launch 7 | `0x14d257289bd246942d6d0996d04f23da2dad8719` | 33 | 71 | 0 | 8.7 s | 7.9 s |
| launch 8 | `0x47bae5cb9fd2958f644d3d0d076c47092de28385` | 33 | 83 | 0 | 9.3 s | 8.7 s |
| launch 9 | `0x4350e096a13ad73efa9da1d721f3bee11c95ae98` | 29 | 65 | 0 | 8.1 s | 8.0 s |

Owner, code and pool papers are read "as of now" by both, as the program does for an older block, so those can only differ if they changed in the seconds between the two readings.

### GRAD `0xfefc6652b039fe99046fc07ef1b7b6de9b99e883`

All 135 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | true | true |  |
| checks.0.found | 6.8% | 6.8% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 24.6% | 24.6% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 2.2% | 2.2% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 7.1% | 7.1% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 57 | 57 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0xc1b83a968225e8a48b87d201f71eeb6ed77c3955 | 0xc1b83a968225e8a48b87d201f71eeb6ed77c3955 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 1.2156821697627873 | 1.2156821697627873 |  |
| report.early | 7.072272605966869 | 7.072272605966869 |  |
| report.groups.0.0.0 | 0x32ea82c2b03cb072afd67af9041822c9caa922a8 | 0x32ea82c2b03cb072afd67af9041822c9caa922a8 |  |
| report.groups.0.0.1 | 0x5aafc1f252d544f744d17a4e734afd6efc47ede4 | 0x5aafc1f252d544f744d17a4e734afd6efc47ede4 |  |
| report.groups.0.0.2 | 0x74968a9419ff0d953185ba8e35f7483d850f7202 | 0x74968a9419ff0d953185ba8e35f7483d850f7202 |  |
| report.groups.0.0.3 | 0x7ec85c45b7a468f34cdfbd5e111bfc7379ed4309 | 0x7ec85c45b7a468f34cdfbd5e111bfc7379ed4309 |  |
| report.groups.0.0.4 | 0xca5b3bbb368db39d223a9fa57a577f9a98a03638 | 0xca5b3bbb368db39d223a9fa57a577f9a98a03638 |  |
| report.groups.0.0.5 | 0xf238d3743fb599b80904f4f4082fc5b67e0d647a | 0xf238d3743fb599b80904f4f4082fc5b67e0d647a |  |
| report.groups.0.0.6 | 0xf5c4f3dc02c3fb9279495a8fef7b0741da956157 | 0xf5c4f3dc02c3fb9279495a8fef7b0741da956157 |  |
| report.groups.0.1 | 2.2039282379061436 | 2.2039282379061436 |  |
| report.groups.1.0.0 | 0x833044f95937f78dba58915453bbe07eedfd1736 | 0x833044f95937f78dba58915453bbe07eedfd1736 |  |
| report.groups.1.0.1 | 0x8f10b468b06c6fd214b65f87778827f7d113f996 | 0x8f10b468b06c6fd214b65f87778827f7d113f996 |  |
| report.groups.1.1 | 0.42565056823234615 | 0.42565056823234615 |  |
| report.groups.2.0.0 | 0x243e224d65d2eeea6ee08a1f8dfc94bdeae9f3ba | 0x243e224d65d2eeea6ee08a1f8dfc94bdeae9f3ba |  |
| report.groups.2.0.1 | 0xebc34523ceed46d6089d4a206c66067ffd3d7823 | 0xebc34523ceed46d6089d4a206c66067ffd3d7823 |  |
| report.groups.2.1 | 0.03315596333967407 | 0.03315596333967407 |  |
| report.holders | 57 | 57 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 63.45161330086013 | 63.45161330086013 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | GRAD | GRAD |  |
| report.token | 0xfefc6652b039fe99046fc07ef1b7b6de9b99e883 | 0xfefc6652b039fe99046fc07ef1b7b6de9b99e883 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 63.45161330086013 | 63.45161330086013 |  |
| report.top.1.address | 0x1990852348c7ab9f29ad13e7e41cef8bc2375cc5 | 0x1990852348c7ab9f29ad13e7e41cef8bc2375cc5 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 6.827308931469496 | 6.827308931469496 |  |
| report.top.2.address | 0x8d8dd62f5363699365867e5f0a598138eddb50c1 | 0x8d8dd62f5363699365867e5f0a598138eddb50c1 |  |
| report.top.2.kind | wallet | wallet |  |
| report.top.2.share | 2.539652063386854 | 2.539652063386854 |  |
| report.top.3.address | 0xc68b75754dfe67808fe8b93e6a7c692d7993f1ee | 0xc68b75754dfe67808fe8b93e6a7c692d7993f1ee |  |
| report.top.3.kind | wallet | wallet |  |
| report.top.3.share | 2.5087703030013717 | 2.5087703030013717 |  |
| report.top.4.address | 0xc4bc96c7b8194902766379841c5fc5fca35d83ad | 0xc4bc96c7b8194902766379841c5fc5fca35d83ad |  |
| report.top.4.kind | wallet | wallet |  |
| report.top.4.share | 2.355404935447567 | 2.355404935447567 |  |
| report.top.5.address | 0x1b8cee659666de59273691f0eec493b16ac1080b | 0x1b8cee659666de59273691f0eec493b16ac1080b |  |
| report.top.5.kind | wallet | wallet |  |
| report.top.5.share | 2.0898418685999567 | 2.0898418685999567 |  |
| report.top.6.address | 0xf238d3743fb599b80904f4f4082fc5b67e0d647a | 0xf238d3743fb599b80904f4f4082fc5b67e0d647a |  |
| report.top.6.kind | wallet | wallet |  |
| report.top.6.share | 1.8796865042359299 | 1.8796865042359299 |  |
| report.top.7.address | 0x20b3c9938d5f01c0efaf16d83e7c24a9a4fde71d | 0x20b3c9938d5f01c0efaf16d83e7c24a9a4fde71d |  |
| report.top.7.kind | wallet | wallet |  |
| report.top.7.share | 1.6562630457085563 | 1.6562630457085563 |  |
| report.top.8.address | 0x413ab3ecaa44c50b62796b4eae8f30bce1ea2142 | 0x413ab3ecaa44c50b62796b4eae8f30bce1ea2142 |  |
| report.top.8.kind | wallet | wallet |  |
| report.top.8.share | 1.6040631674609218 | 1.6040631674609218 |  |
| report.top.9.address | 0xbb3117c28e857f87be97b5ddc8c1a62ff5139209 | 0xbb3117c28e857f87be97b5ddc8c1a62ff5139209 |  |
| report.top.9.kind | wallet | wallet |  |
| report.top.9.share | 1.5935042128898487 | 1.5935042128898487 |  |
| report.top.10.address | 0x828a00e311c7b0e212fc7c71e33085aebc2fa1ce | 0x828a00e311c7b0e212fc7c71e33085aebc2fa1ce |  |
| report.top.10.kind | wallet | wallet |  |
| report.top.10.share | 1.5354477957490342 | 1.5354477957490342 |  |
| report.top.11.address | 0x059e9a197de76646fca30939a83deeee72d80fd2 | 0x059e9a197de76646fca30939a83deeee72d80fd2 |  |
| report.top.11.kind | wallet | wallet |  |
| report.top.11.share | 1.4557599102064844 | 1.4557599102064844 |  |
| report.top.12.address | 0xa9b108fa86289692a3e5c9fe6b2c895be9519154 | 0xa9b108fa86289692a3e5c9fe6b2c895be9519154 |  |
| report.top.12.kind | wallet | wallet |  |
| report.top.12.share | 1.3615722884836778 | 1.3615722884836778 |  |
| report.top.13.address | 0x000000000000000000000000000000000000dead | 0x000000000000000000000000000000000000dead |  |
| report.top.13.kind | burned | burned |  |
| report.top.13.share | 1.2156821697627873 | 1.2156821697627873 |  |
| report.top.14.address | 0x36ba20c010418061b6d409d82078cd60b63fc832 | 0x36ba20c010418061b6d409d82078cd60b63fc832 |  |
| report.top.14.kind | wallet | wallet |  |
| report.top.14.share | 1.1259883986378232 | 1.1259883986378232 |  |
| report.top.15.address | 0xf72396a241e7172e4dd1c1a3c0087b3e77c281a7 | 0xf72396a241e7172e4dd1c1a3c0087b3e77c281a7 |  |
| report.top.15.kind | wallet | wallet |  |
| report.top.15.share | 0.9371210583080778 | 0.9371210583080778 |  |
| report.top.16.address | 0x9a9c83ef33866c01950f37a21000ee1559b8129d | 0x9a9c83ef33866c01950f37a21000ee1559b8129d |  |
| report.top.16.kind | wallet | wallet |  |
| report.top.16.share | 0.8165080896106556 | 0.8165080896106556 |  |
| report.top.17.address | 0xbe459244fcb2aeeef0783cbaf4ef60c9e9272342 | 0xbe459244fcb2aeeef0783cbaf4ef60c9e9272342 |  |
| report.top.17.kind | wallet | wallet |  |
| report.top.17.share | 0.796598980953668 | 0.796598980953668 |  |
| report.top.18.address | 0x68cd4df4c59136acb4e42e2b955dc83cf6566193 | 0x68cd4df4c59136acb4e42e2b955dc83cf6566193 |  |
| report.top.18.kind | wallet | wallet |  |
| report.top.18.share | 0.7826727918458268 | 0.7826727918458268 |  |
| report.top.19.address | 0x018bd2d948c784335d8f94e5c368fd1cea316ac7 | 0x018bd2d948c784335d8f94e5c368fd1cea316ac7 |  |
| report.top.19.kind | wallet | wallet |  |
| report.top.19.share | 0.47731336098791866 | 0.47731336098791866 |  |
| report.transfers | 280 | 280 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### PONS `0x39dbed3a2bd333467115de45665cc57f813c4571`

All 1 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| refused | this token has more than 200000 transfers, which is too much to add up here | this token has more than 200000 transfers, which is too much to add up here |  |

### WETH `0x0bd7d308f8e1639fab988df18a8011f41eacad73`

All 1 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| refused | this token has more than 200000 transfers, which is too much to add up here | this token has more than 200000 transfers, which is too much to add up here |  |

### launch 1 `0xd2c874fae83627fd5ef712cd6df7d1556ecd7e55`

All 92 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 8 | 8 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0x51ea32af68c6be0bb6b5b492cabe366647cbe4a3 | 0x51ea32af68c6be0bb6b5b492cabe366647cbe4a3 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 0 | 0 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 8 | 8 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.99933109933166 | 99.99933109933166 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | MELY | MELY |  |
| report.token | 0xd2c874fae83627fd5ef712cd6df7d1556ecd7e55 | 0xd2c874fae83627fd5ef712cd6df7d1556ecd7e55 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 99.99933109933166 | 99.99933109933166 |  |
| report.top.1.address | 0x4a938ba2623300a8844dfd714b296a031dcd0027 | 0x4a938ba2623300a8844dfd714b296a031dcd0027 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 0.0005577303039566172 | 0.0005577303039566172 |  |
| report.top.2.address | 0xf24674ca7a07f32256dad94250ca5be2da1a5b1f | 0xf24674ca7a07f32256dad94250ca5be2da1a5b1f |  |
| report.top.2.kind | wallet | wallet |  |
| report.top.2.share | 0.00011117036438830623 | 0.00011117036438830623 |  |
| report.top.3.address | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 |  |
| report.top.3.kind | wallet | wallet |  |
| report.top.3.share | 1.27136857e-17 | 1.27136857e-17 |  |
| report.top.4.address | 0xe8d7c2a9c81d89e5282b6dc63346fb014532cc3c | 0xe8d7c2a9c81d89e5282b6dc63346fb014532cc3c |  |
| report.top.4.kind | wallet | wallet |  |
| report.top.4.share | 1.1833e-21 | 1.1833e-21 |  |
| report.top.5.address | 0x54966c7ac605b43b6295131bce4e4046c508d949 | 0x54966c7ac605b43b6295131bce4e4046c508d949 |  |
| report.top.5.kind | wallet | wallet |  |
| report.top.5.share | 1.0821e-21 | 1.0821e-21 |  |
| report.top.6.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.6.kind | locked | locked |  |
| report.top.6.share | 3.38e-22 | 3.38e-22 |  |
| report.top.7.address | 0xd3cf0999fb819f654ca870b0ececed2f969060f7 | 0xd3cf0999fb819f654ca870b0ececed2f969060f7 |  |
| report.top.7.kind | wallet | wallet |  |
| report.top.7.share | 4e-25 | 4e-25 |  |
| report.top.8.address | 0x8f10b468b06c6fd214b65f87778827f7d113f996 | 0x8f10b468b06c6fd214b65f87778827f7d113f996 |  |
| report.top.8.kind | contract | contract |  |
| report.top.8.share | 1e-25 | 1e-25 |  |
| report.top.9.address | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 |  |
| report.top.9.kind | wallet | wallet |  |
| report.top.9.share | 1e-25 | 1e-25 |  |
| report.transfers | 277 | 277 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 2 `0x0f189eac2a691b20d248fe36e7d1b72d9c0a9715`

All 92 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.1% | 0.1% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.1% | 0.1% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 9 | 9 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | true | true |  |
| checks.9.found | 18 | 18 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0xa60e892ab5fbf4754e3052b7643e48a1bd6b3065 | 0xa60e892ab5fbf4754e3052b7643e48a1bd6b3065 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 18 | 18 |  |
| report.creator.sent | 34.56453335420363 | 34.56453335420363 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 9 | 9 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.92848902851588 | 99.92848902851588 |  |
| report.pool_locked | null | null |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | gm | gm |  |
| report.token | 0x0f189eac2a691b20d248fe36e7d1b72d9c0a9715 | 0x0f189eac2a691b20d248fe36e7d1b72d9c0a9715 |  |
| report.top.0.address | 0xa6645d930ed18c59c4359d98bbc2e2c382931143 | 0xa6645d930ed18c59c4359d98bbc2e2c382931143 |  |
| report.top.0.kind | sale | sale |  |
| report.top.0.share | 99.88935534763718 | 99.88935534763718 |  |
| report.top.1.address | 0xffa1f1e650235ad5cbb74cb781d9ddcb3207dbd5 | 0xffa1f1e650235ad5cbb74cb781d9ddcb3207dbd5 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 0.062198495274601244 | 0.062198495274601244 |  |
| report.top.2.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.2.kind | pool | pool |  |
| report.top.2.share | 0.0391336808787007 | 0.0391336808787007 |  |
| report.top.3.address | 0x5bcd4a0967e2de7be10ff92d48b1ee2ca1891aa0 | 0x5bcd4a0967e2de7be10ff92d48b1ee2ca1891aa0 |  |
| report.top.3.kind | wallet | wallet |  |
| report.top.3.share | 0.003740851844994489 | 0.003740851844994489 |  |
| report.top.4.address | 0x00349b6a31e8bb582b747135fc5a6763ce900000 | 0x00349b6a31e8bb582b747135fc5a6763ce900000 |  |
| report.top.4.kind | wallet | wallet |  |
| report.top.4.share | 0.0036154839542862556 | 0.0036154839542862556 |  |
| report.top.5.address | 0xcb373b34726803443ffab953449c60e6d3141dfa | 0xcb373b34726803443ffab953449c60e6d3141dfa |  |
| report.top.5.kind | wallet | wallet |  |
| report.top.5.share | 0.0019559404102376266 | 0.0019559404102376266 |  |
| report.top.6.address | 0x0d5389cfd87471a64ff1c7b1f264c7b49a1f9b6f | 0x0d5389cfd87471a64ff1c7b1f264c7b49a1f9b6f |  |
| report.top.6.kind | wallet | wallet |  |
| report.top.6.share | 1.0000000000000001e-7 | 1.0000000000000001e-7 |  |
| report.top.7.address | 0xd657bf12b59dfde3573c521abc3b111b62dfe3c5 | 0xd657bf12b59dfde3573c521abc3b111b62dfe3c5 |  |
| report.top.7.kind | wallet | wallet |  |
| report.top.7.share | 1.0000000000000001e-7 | 1.0000000000000001e-7 |  |
| report.top.8.address | 0xec96ec8054f65b7184d13dfaae0a6cc7e41d8bfc | 0xec96ec8054f65b7184d13dfaae0a6cc7e41d8bfc |  |
| report.top.8.kind | wallet | wallet |  |
| report.top.8.share | 8.266134803e-16 | 8.266134803e-16 |  |
| report.top.9.address | 0x54966c7ac605b43b6295131bce4e4046c508d949 | 0x54966c7ac605b43b6295131bce4e4046c508d949 |  |
| report.top.9.kind | wallet | wallet |  |
| report.top.9.share | 1.2295e-21 | 1.2295e-21 |  |
| report.top.10.address | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 |  |
| report.top.10.kind | wallet | wallet |  |
| report.top.10.share | 1e-25 | 1e-25 |  |
| report.transfers | 234 | 234 |  |
| report.unknown.0 | whether its pool can be emptied | whether its pool can be emptied |  |
| report.unknown.1 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 3 `0x08c1e8c8548a78251635d3c6c3f6a4760021b029`

All 71 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 1 | 1 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0x9f38a47f922654383a8fd1ee048d1db121ea2992 | 0x9f38a47f922654383a8fd1ee048d1db121ea2992 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 2.0098480400961285 | 2.0098480400961285 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 1 | 1 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 100 | 100 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | Noelle | Noelle |  |
| report.token | 0x08c1e8c8548a78251635d3c6c3f6a4760021b029 | 0x08c1e8c8548a78251635d3c6c3f6a4760021b029 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 100 | 100 |  |
| report.top.1.address | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 9.0836588e-18 | 9.0836588e-18 |  |
| report.top.2.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.2.kind | locked | locked |  |
| report.top.2.share | 3.38e-22 | 3.38e-22 |  |
| report.transfers | 97 | 97 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 4 `0x9c8a8dcddcb8606c2558463201532a750b785e4c`

All 68 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | -0.0% | -0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 0 | 0 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0x9267add28c078dc5f67dfedc7d155bf2f84fe1c8 | 0x9267add28c078dc5f67dfedc7d155bf2f84fe1c8 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 3.9404980572192114 | 3.9404980572192114 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 0 | 0 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 100 | 100 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | shp | shp |  |
| report.token | 0x9c8a8dcddcb8606c2558463201532a750b785e4c | 0x9c8a8dcddcb8606c2558463201532a750b785e4c |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 100 | 100 |  |
| report.top.1.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.1.kind | locked | locked |  |
| report.top.1.share | 3.38e-22 | 3.38e-22 |  |
| report.transfers | 86 | 86 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 5 `0x1e042f14658677b33098c9fd5731c2442352cda5`

All 80 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 4 | 4 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0xf3d76a86b30ba343561ace30b5edd85e76c46df5 | 0xf3d76a86b30ba343561ace30b5edd85e76c46df5 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 11.083668827370415 | 11.083668827370415 |  |
| report.early | 8.9800686e-18 | 8.9800686e-18 |  |
| report.groups | [] | [] |  |
| report.holders | 4 | 4 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.9999997 | 99.9999997 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | 247 | 247 |  |
| report.token | 0x1e042f14658677b33098c9fd5731c2442352cda5 | 0x1e042f14658677b33098c9fd5731c2442352cda5 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 99.9999997 | 99.9999997 |  |
| report.top.1.address | 0xdc88b45d7481ae7df5215dc69d914d6a65ca9777 | 0xdc88b45d7481ae7df5215dc69d914d6a65ca9777 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 2.0000000000000002e-7 | 2.0000000000000002e-7 |  |
| report.top.2.address | 0x7d7fce32364b6858bc77750045a7279dc76366be | 0x7d7fce32364b6858bc77750045a7279dc76366be |  |
| report.top.2.kind | wallet | wallet |  |
| report.top.2.share | 1.0000000000000001e-7 | 1.0000000000000001e-7 |  |
| report.top.3.address | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 | 0x8382465b2087cfdd9181ea38e6dc7a49e586f946 |  |
| report.top.3.kind | wallet | wallet |  |
| report.top.3.share | 8.9800686e-18 | 8.9800686e-18 |  |
| report.top.4.address | 0x83d770269d0a5c118403e193124d8cb25b200c3e | 0x83d770269d0a5c118403e193124d8cb25b200c3e |  |
| report.top.4.kind | wallet | wallet |  |
| report.top.4.share | 5.9415345000000004e-18 | 5.9415345000000004e-18 |  |
| report.top.5.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.5.kind | locked | locked |  |
| report.top.5.share | 1.7015761e-18 | 1.7015761e-18 |  |
| report.transfers | 60 | 60 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 6 `0xc852475767c138c594f3180f346b6ea7f277e4a2`

All 71 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 1 | 1 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0xdeaf7d3957a947ba655b5228cfa23e5bfe41dedf | 0xdeaf7d3957a947ba655b5228cfa23e5bfe41dedf |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 3.176572960065883 | 3.176572960065883 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 1 | 1 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.99999989999999 | 99.99999989999999 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | SUPERCYCLE | SUPERCYCLE |  |
| report.token | 0xc852475767c138c594f3180f346b6ea7f277e4a2 | 0xc852475767c138c594f3180f346b6ea7f277e4a2 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 99.99999989999999 | 99.99999989999999 |  |
| report.top.1.address | 0x7d7fce32364b6858bc77750045a7279dc76366be | 0x7d7fce32364b6858bc77750045a7279dc76366be |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 1.0000000000000001e-7 | 1.0000000000000001e-7 |  |
| report.top.2.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.2.kind | locked | locked |  |
| report.top.2.share | 1.3768345e-18 | 1.3768345e-18 |  |
| report.transfers | 35 | 35 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 7 `0x14d257289bd246942d6d0996d04f23da2dad8719`

All 71 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 3 | 3 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0xf5945a6e8a2a58984b52061343d4b3d513519b5d | 0xf5945a6e8a2a58984b52061343d4b3d513519b5d |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 0.5740664023199384 | 0.5740664023199384 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 3 | 3 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.96510388692519 | 99.96510388692519 |  |
| report.pool_locked | null | null |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | VONYX | VONYX |  |
| report.token | 0x14d257289bd246942d6d0996d04f23da2dad8719 | 0x14d257289bd246942d6d0996d04f23da2dad8719 |  |
| report.top.0.address | 0x0eb4a803954217492473df766f239106c77736f2 | 0x0eb4a803954217492473df766f239106c77736f2 |  |
| report.top.0.kind | sale | sale |  |
| report.top.0.share | 99.96510388692519 | 99.96510388692519 |  |
| report.top.1.address | 0x05036487d03474cdb34347982d05f4e05795172b | 0x05036487d03474cdb34347982d05f4e05795172b |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 0.03459978059286366 | 0.03459978059286366 |  |
| report.top.2.address | 0xc06ebbefd94032b85424d51906e2a335efae264b | 0xc06ebbefd94032b85424d51906e2a335efae264b |  |
| report.top.2.kind | wallet | wallet |  |
| report.top.2.share | 0.00029633248195326875 | 0.00029633248195326875 |  |
| report.top.3.address | 0x8f10b468b06c6fd214b65f87778827f7d113f996 | 0x8f10b468b06c6fd214b65f87778827f7d113f996 |  |
| report.top.3.kind | contract | contract |  |
| report.top.3.share | 1e-25 | 1e-25 |  |
| report.transfers | 33 | 33 |  |
| report.unknown.0 | whether its pool can be emptied | whether its pool can be emptied |  |
| report.unknown.1 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 8 `0x47bae5cb9fd2958f644d3d0d076c47092de28385`

All 83 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 5 | 5 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 0 | 0 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| checks.10.broken | false | false |  |
| checks.10.found | no, locked | no, locked |  |
| checks.10.limit | no, locked | no, locked |  |
| checks.10.what | pool can be emptied | pool can be emptied |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0x987c68f149b69c237407a068d542f04f8f0cfdce | 0x987c68f149b69c237407a068d542f04f8f0cfdce |  |
| report.creator.holds | 4.985958539e-16 | 4.985958539e-16 |  |
| report.creator.other_launches | 0 | 0 |  |
| report.creator.sent | 0.306717070998507 | 0.306717070998507 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 5 | 5 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 99.99999976648914 | 99.99999976648914 |  |
| report.pool_locked | true | true |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | DITTO | DITTO |  |
| report.token | 0x47bae5cb9fd2958f644d3d0d076c47092de28385 | 0x47bae5cb9fd2958f644d3d0d076c47092de28385 |  |
| report.top.0.address | 0x8366a39cc670b4001a1121b8f6a443a643e40951 | 0x8366a39cc670b4001a1121b8f6a443a643e40951 |  |
| report.top.0.kind | pool | pool |  |
| report.top.0.share | 99.99999976648914 | 99.99999976648914 |  |
| report.top.1.address | 0xb26fae4804a1479c7be3f7cda38ada69d3494a81 | 0xb26fae4804a1479c7be3f7cda38ada69d3494a81 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 2.3351085359080651e-7 | 2.3351085359080651e-7 |  |
| report.top.2.address | 0xa079523f416bf03eda3b3d17b3aeafbbf3004d44 | 0xa079523f416bf03eda3b3d17b3aeafbbf3004d44 |  |
| report.top.2.kind | wallet | wallet |  |
| report.top.2.share | 6.963384269e-16 | 6.963384269e-16 |  |
| report.top.3.address | 0x9479abb052b1cda6e8b015c7d6ac4ec3b0089e7a | 0x9479abb052b1cda6e8b015c7d6ac4ec3b0089e7a |  |
| report.top.3.kind | wallet | wallet |  |
| report.top.3.share | 5.306103758e-16 | 5.306103758e-16 |  |
| report.top.4.address | 0x987c68f149b69c237407a068d542f04f8f0cfdce | 0x987c68f149b69c237407a068d542f04f8f0cfdce |  |
| report.top.4.kind | creator | creator |  |
| report.top.4.share | 4.985958539e-16 | 4.985958539e-16 |  |
| report.top.5.address | 0xa147624fd91da5586ed01506ddf598888e7a4631 | 0xa147624fd91da5586ed01506ddf598888e7a4631 |  |
| report.top.5.kind | locked | locked |  |
| report.top.5.share | 3.38e-22 | 3.38e-22 |  |
| report.top.6.address | 0x32ea82c2b03cb072afd67af9041822c9caa922a8 | 0x32ea82c2b03cb072afd67af9041822c9caa922a8 |  |
| report.top.6.kind | contract | contract |  |
| report.top.6.share | 1e-25 | 1e-25 |  |
| report.transfers | 33 | 33 |  |
| report.unknown.0 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |

### launch 9 `0x4350e096a13ad73efa9da1d721f3bee11c95ae98`

All 65 fields are the same.

| Field | Program (Rust) | Bot (JavaScript) | |
|---|---|---|---|
| checks.0.broken | false | false |  |
| checks.0.found | 0.0% | 0.0% |  |
| checks.0.limit | 5% at most | 5% at most |  |
| checks.0.what | largest holder | largest holder |  |
| checks.1.broken | false | false |  |
| checks.1.found | 0.0% | 0.0% |  |
| checks.1.limit | 25% at most | 25% at most |  |
| checks.1.what | ten largest holders | ten largest holders |  |
| checks.2.broken | false | false |  |
| checks.2.found | 0.0% | 0.0% |  |
| checks.2.limit | 10% at most | 10% at most |  |
| checks.2.what | largest group of linked wallets | largest group of linked wallets |  |
| checks.3.broken | false | false |  |
| checks.3.found | 0.0% | 0.0% |  |
| checks.3.limit | 15% at most | 15% at most |  |
| checks.3.what | still held by the first buyers | still held by the first buyers |  |
| checks.4.broken | true | true |  |
| checks.4.found | 1 | 1 |  |
| checks.4.limit | 100 at least | 100 at least |  |
| checks.4.what | holders | holders |  |
| checks.5.broken | false | false |  |
| checks.5.found | no | no |  |
| checks.5.limit | no | no |  |
| checks.5.what | contract has an owner | contract has an owner |  |
| checks.6.broken | false | false |  |
| checks.6.found | no known way | no known way |  |
| checks.6.limit | no known way | no known way |  |
| checks.6.what | code can be changed | code can be changed |  |
| checks.7.broken | false | false |  |
| checks.7.found | none so far | none so far |  |
| checks.7.limit | none so far | none so far |  |
| checks.7.what | tokens made after the start | tokens made after the start |  |
| checks.8.broken | false | false |  |
| checks.8.found | 0.0% | 0.0% |  |
| checks.8.limit | 5% at most | 5% at most |  |
| checks.8.what | held by its creator | held by its creator |  |
| checks.9.broken | false | false |  |
| checks.9.found | 1 | 1 |  |
| checks.9.limit | 3 at most | 3 at most |  |
| checks.9.what | other tokens of the creator, 13 days | other tokens of the creator, 13 days |  |
| report.block | 150016550 | 150016550 |  |
| report.code_can_change | false | false |  |
| report.creator.address | 0x193254587ec9f61721e5c3f55bba892644de0617 | 0x193254587ec9f61721e5c3f55bba892644de0617 |  |
| report.creator.holds | 0 | 0 |  |
| report.creator.other_launches | 1 | 1 |  |
| report.creator.sent | 1.7026505178163946 | 1.7026505178163946 |  |
| report.early | 0 | 0 |  |
| report.groups | [] | [] |  |
| report.holders | 1 | 1 |  |
| report.made_later | false | false |  |
| report.owner | null | null |  |
| report.pool | 100 | 100 |  |
| report.pool_locked | null | null |  |
| report.supply | 1000000000 | 1000000000 |  |
| report.symbol | BSIDE | BSIDE |  |
| report.token | 0x4350e096a13ad73efa9da1d721f3bee11c95ae98 | 0x4350e096a13ad73efa9da1d721f3bee11c95ae98 |  |
| report.top.0.address | 0x90b5b70e6750a3eeff599746bbbcb68c82db8346 | 0x90b5b70e6750a3eeff599746bbbcb68c82db8346 |  |
| report.top.0.kind | sale | sale |  |
| report.top.0.share | 100 | 100 |  |
| report.top.1.address | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 | 0xe71e46a8dd85bb3818fbbdaf8179da50a12d7166 |  |
| report.top.1.kind | wallet | wallet |  |
| report.top.1.share | 1e-25 | 1e-25 |  |
| report.transfers | 29 | 29 |  |
| report.unknown.0 | whether its pool can be emptied | whether its pool can be emptied |  |
| report.unknown.1 | who controlled the contract at that block: owner, code and pool papers are as of now | who controlled the contract at that block: owner, code and pool papers are as of now |  |
