# Edited photos: what editors leave, and what stego-core does with it

This file records how stego-core treats a photo that was edited after it was taken. The rule is
to keep everything as the input file has it wherever possible, and where something must change,
to say what changed. What each editor writes is listed in [editors.md](editors.md); this file is
the scheme behind the code.

## The cases

| What an edited file may hold                                                                                                                               | What stego-core does                                                            | Notice                            |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- | --------------------------------- |
| Apple's table of restart places left stale (a resized iPhone photo: 117 markers, a table of 188)                                                           | keeps the table as found, as wrong as it was                                    | `StaleRestartPlaces`              |
| An MPF index or a preview offset that misses its image (Windows Photos keeps the camera's MPF; an edited iPhone 12 Pro Max lists its gain map 2 bytes off) | keeps every field as found and writes with the file's length kept               | `KeptAsFound`                     |
| Data after the image of a kind not known                                                                                                                   | keeps it byte for byte, the length kept                                         | `KeptAsFound`                     |
| A Motion Photo video, or a second picture larger than half the photo in data not followed                                                                  | refuses: a near-duplicate of the scene helps a detector                         | `Video`, `SecondPicture` (errors) |
| A content credential (C2PA)                                                                                                                                | refuses the photo: any change breaks the signature, which anyone can check      | `Signed` (an error)               |
| Progressive coding (GIMP saves 47 % of its files so, Photoshop 17 %)                                                                                       | refuses for now; progressive writing is planned ([roadmap](../docs/ROADMAP.md)) | `JpegProfile` (an error)          |
| A scan that does not code back to its exact bytes                                                                                                          | refuses for now; writing it in this crate's coding, with a notice, is planned   | `NotReproducible` (an error)      |
| A baseline scan whose header says Se = 0 (Samsung Gallery)                                                                                                 | refuses for now; keeping the header as written is planned                       | `JpegProfile` (an error)          |

Keeping a field as found, rather than writing it right, matters: an editor's file with a stale or
wrong field that suddenly became right would show that something else touched it. With the
file's length kept, nothing after the image moves, so no field has to be followed at all.

## What the person is told

Every written photo carries `Notice::KeepOriginalPrivate`: the original shows the change. In the
simple mode (`Handling::Simple`) that, and for a camera that leaves its memory in its files the
care for the photos taken just before and after, is all the person sees. In the advanced mode
every notice above is shown as well.
