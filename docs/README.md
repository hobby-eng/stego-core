# stego-core documentation

Start with the [README](../README.md). The documents below give the details.

| Document                                         | What it covers                                                                                                       |
| ------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------- |
| [How it works](TECHNICAL.md)                     | JPEG handling, site rules, the coders, cost models, records and keys, sets of photos, protection                     |
| [API reference](API.md)                          | Every public item and every `stego-lab` command, built from the code (`cargo xtask api`)                             |
| [Carrier formats](formats/README.md)             | Each format from zero: how it stores a picture, where data could hide, which places the core takes and why           |
| [Deviations](DEVIATIONS.md)                      | Everything a photo carries besides a plain JPEG, and what each setting does with it                                  |
| [Checked devices](DEVICES.md)                    | Every phone, tablet, camera and drone model checked, and whether its photos are accepted                             |
| [Third-party notices](../THIRD_PARTY_NOTICES.md) | Dependencies, why each is used, and the published algorithms implemented                                             |
| [Roadmap](ROADMAP.md)                            | What is planned, proofs included                                                                                     |
| [Changelog](../CHANGELOG.md)                     | Changes by version                                                                                                   |
| [Research records](research/README.md)           | What devices and editors put into a JPEG, where the checked photos came from, cost models of MP3, the window toolkit |
| [Targets](audits/TARGETS.md)                     | The targets, how CI and an audit check each, and the fuzzing budgets                                                 |
| [Security](../SECURITY.md)                       | What a written photo gives away, secrets in memory, files from others, reporting a problem                           |
