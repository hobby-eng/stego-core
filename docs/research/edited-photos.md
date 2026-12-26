# Edited photos: what editors leave, and what stego-core does with it

This file records how stego-core treats a photo that was edited after it was taken. The rule is
to keep everything as the input file has it wherever possible, and where something must change,
to say what changed. What each editor writes is listed in [editors.md](editors.md); this file is
the scheme behind the code.

## The cases

| What an edited file may hold                                                                                                                               | What stego-core does                                                                                                                                                     | Notice                                              |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------- |
| Apple's table of restart places left stale (a resized iPhone photo: 117 markers, a table of 188)                                                           | keeps the table as found, as wrong as it was                                                                                                                             | `StaleRestartPlaces`                                |
| An MPF index or a preview offset that misses its image (Windows Photos keeps the camera's MPF; an edited iPhone 12 Pro Max lists its gain map 2 bytes off) | keeps every field as found and writes with the file's length kept                                                                                                        | `KeptAsFound`                                       |
| An XMP container left behind by an HDR photo saved again without its gain map, or with another length of the main image than it has                        | keeps the entries as found, a new length too; writes a length of the main image that was true for the new file ([DEVIATIONS.md](../DEVIATIONS.md), H20)                  | none of its own                                     |
| Data after the image of a kind not known                                                                                                                   | keeps it byte for byte, the length kept                                                                                                                                  | `KeptAsFound`                                       |
| A Motion Photo video, or a second picture larger than half the photo in data not followed                                                                  | refuses: a near-duplicate of the scene helps a detector                                                                                                                  | `Video`, `SecondPicture` (errors)                   |
| A content credential (C2PA)                                                                                                                                | refuses the photo: any change breaks the signature, which anyone can check                                                                                               | `Signed` (an error)                                 |
| The camera's own image authentication turned on in the maker note (Canon, Nikon)                                                                           | refuses writing; the photo still opens and reads                                                                                                                         | `Signed` (an error)                                 |
| A Samsung record of a kind not known, which may check the image                                                                                            | kept in place with the length; `strict` refuses it                                                                                                                       | `SuspectRecord` (a notice; an error under `strict`) |
| Progressive coding (GIMP saves 47 % of its files so, Photoshop 17 %)                                                                                       | writes it with the same scans and tables made again, a new length ([DEVIATIONS.md](../DEVIATIONS.md), J6); tables of an encoder not known are refused                    | `LengthNotKept`, `NotReproducible` (errors)         |
| A scan that does not code back to its exact bytes                                                                                                          | refuses: re-encoding belongs to a new JPEG ([DEVIATIONS.md](../DEVIATIONS.md), J9); intervals padded unlike, the common cause in phones, are written back as found (J13) | `NotReproducible` (an error)                        |
| A baseline scan whose header says Se = 0 (Samsung Gallery)                                                                                                 | taken, the header kept as written (decoders ignore Se in baseline; J8)                                                                                                   | none                                                |

Keeping a field as found, rather than writing it right, matters: an editor's file with a stale or
wrong field that suddenly became right would show that something else touched it. With the
file's length kept, nothing after the image moves, so no field has to be followed at all.

## What the person is told

Every written photo carries `Notice::KeepOriginalPrivate`: the original shows the change. In the
simple mode (`Handling::Simple`) the person sees the notices that ask something of them
(`Notice::essential`): that one; for a camera that leaves its memory in its files, the care for
the photos taken just before and after; data kept as found, with a request for a sample photo; and
a record that may check the image. In the advanced mode every notice above is shown as well.
