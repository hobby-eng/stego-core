# Carrier formats

Each format stego-core can hide a record in gets a folder of its own here: how the format stores a
picture or a sound, every place where data could hide in it, which of them the core takes and why
the others are left alone. The exact behaviour stays in [How it works](../TECHNICAL.md) and
[Deviations](../DEVIATIONS.md); these guides explain it from zero and point there.

| Format           | State in this version                                                 | Guide                                                 |
| ---------------- | --------------------------------------------------------------------- | ----------------------------------------------------- |
| JPEG             | baseline and extended sequential JPEG with 8-bit samples              | [jpeg/README.md](jpeg/README.md)                      |
| Progressive JPEG | refused for now (`JpegProfile`); planned                              | [Roadmap](../ROADMAP.md#formats)                      |
| JPEG XL          | planned in three steps; its folder comes with its support             | [Roadmap](../ROADMAP.md#formats)                      |
| MP3              | studied; planned as a module of its own, behind its own build feature | [research/mp3-methods.md](../research/mp3-methods.md) |
| AAC              | planned after MP3                                                     | [Roadmap](../ROADMAP.md#formats)                      |

Every format is a module of its own behind one Cargo feature (`jpeg` on by default, every other
format off until its measurements and audit are done), as [AGENTS.md](../../AGENTS.md) and the
[roadmap](../ROADMAP.md#formats) describe.
