# MP3 cost models: what exists, what detects them, what fits stego-core

This file is the research behind the choice of a cost model for MP3 in stego-core. stego-core
changes JPEG coefficients by ±1 with an STC and per-site costs from J-UNIWARD, J-MiPOD, J-CRFW or
UERD; for MP3 it must edit an existing file without re-encoding, keep every length (frames, bit
reservoir, `part2_3_length`), and give the STC an additive cost per site and direction. The file
lists the published MP3 methods that come with a cost function, asks whether the JPEG cost ideas
carry over, names the detectors they were tested against, describes the tools that hide data in
MP3 today and the detector code that is public, and ends with a recommendation and the open
questions our own measurements must settle.

Searched on 2026-12-05 and 2026-12-06: Crossref, Semantic Scholar (with the citation lists of
every paper below), arXiv, OpenAlex, SourceForge and GitHub. Elsevier, Springer, Wiley, ACM and
IEEE pages could not be read automatically, so most entries rest on the abstract the publisher
deposited; each claim says whether the full text was read (**full**) or only the abstract
(**abstract**). Full texts read: EECS, WASDN and RHFCN (the authors' copies in
[tf_audio_steganalysis](https://github.com/Charleswyt/tf_audio_steganalysis/tree/master/papers/references)),
Spec-ResNet ([arXiv 1901.06838v2](https://arxiv.org/abs/1901.06838)), the two UnderMP3Cover and
MP3Stego steganalysis papers and StegoHound (arXiv versions), a survey of 15 audio
steganography tools ([Marszałek, Bilski 2023](https://doi.org/10.24425/ijet.2023.144340)) and the
[OpenPuff 4.01 manual](https://embeddedsw.net/doc/OpenPuff_Help_EN.pdf).

## Where a change fits without changing a length

A Layer III granule holds 576 quantized MDCT values (QMDCT) in three regions: `big_values`, coded
in pairs with Huffman tables 0–31, where a value of 15 or more carries its excess in extra
"linbits"; `count1`, coded in quadruples of values in {−1, 0, 1}; and a zero region that is not
coded. Every non-zero value has a sign bit, written after its codeword and linbits
([EECS, §2](https://doi.org/10.1007/978-3-319-64185-0_16), **full**). That leaves three kinds of
length-neutral sites:

| Channel                       | What a change does to the QMDCT                                                                                                                                                                                                                  | Direction                       |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------- |
| Sign bit of a non-zero value  | x becomes −x, a change of 2·\|x\|                                                                                                                                                                                                                | one (binary)                    |
| Linbits of a value ≥ 15       | \|x\| moves by ±1 inside the escape field; 15 cannot go down and the field's top cannot go up                                                                                                                                                    | two (ternary), one at the edges |
| Equal-length Huffman codeword | a pair (x, y) becomes another pair whose codeword has the same length, the same number of sign bits and the same linbits flags ([EECS, conditions C1–C3](https://doi.org/10.1007/978-3-319-64185-0_16), **full**); EECS keeps to values below 15 | one, by a fixed mapping         |

Two file-level facts, both from LAME's own sources:

- The optional frame CRC covers header bytes 2–3 and the side information only, not the main data
  (`CRC_writeheader` in LAME's `libmp3lame/bitstream.c`, read in the
  [copy vendored by OpenMPT](https://github.com/OpenMPT/openmpt/blob/master/include/lame/libmp3lame/bitstream.c)).
  Changing signs, linbits or codewords leaves it valid.
- A LAME tag stores `MusicCRC`, a CRC-16 of every music frame as LAME wrote them, and a CRC-16 of
  the tag itself (bytes $BC–$BF of the tag frame). The tag specification says a correct
  `MusicCRC` means the music data is identical to what LAME encoded, and that a tool which changes
  the frames leaves it invalid ([LAME tag specification](http://gabriel.mp3-tech.org/mp3infotag.html);
  LAME accumulates it over every frame byte it writes, `UpdateMusicCRC` in
  [VbrTag.c](https://github.com/OpenMPT/openmpt/blob/master/include/lame/libmp3lame/VbrTag.c)).
  A written file whose `MusicCRC` no longer matches shows that the frames were touched. It has to
  be recomputed, with the tag CRC, when the cover's was correct, and kept as found when it was
  already wrong (as stego-core does with Apple's restart table in JPEG).

## Embedding methods with a cost function

Five of the six MP3 methods below come from one group at the Institute of Information
Engineering, CAS; the 2024 one has a different author. None comes with source code; the group's
steganalysis repository ships only closed Windows executables of an HCM encoder with cost and STC
options and of a QMDCT extractor
([tools](https://github.com/Charleswyt/tf_audio_steganalysis/tree/master/data_processing/python_scripts/tools)).

| Method                            | Year, venue                                                                      | Channel                                                          | Cost principle                                                                                                                                                               | Edits an existing MP3                                           | Reported security                                                                                                                 | Read     |
| --------------------------------- | -------------------------------------------------------------------------------- | ---------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------- | -------- |
| EECS (Yang et al.)                | 2017, IWDW, LNCS 10431, [doi](https://doi.org/10.1007/978-3-319-64185-0_16)      | equal-length Huffman substitution, values < 15                   | perceptual: change size \|Δx\|+\|Δy\| divided by log₂ of the absolute threshold of hearing at the two lines' frequencies (+σ = 10); binary STC, h = 7                        | no: inside LAME 3.99.5, between quantization and Huffman coding | own test with Markov and JRM features + SVM: accuracy < 55 % at 128 kbps, α = 0.25; < 75 % at the largest payload                 | full     |
| AHCM (Yi et al.)                  | 2019, IEEE TIFS 14(8), [doi](https://doi.org/10.1109/TIFS.2019.2895200)          | equal-length Huffman codes, mapping rebuilt per frame from a key | psychoacoustic model within a frame plus a frame-level perceptual distortion across frames; an "optimal frame path"; STC                                                     | not stated                                                      | accuracy < 65 % at 320 kbps and 11 kbps payload; 11.8–13.4 % below earlier methods (detector not named)                           | abstract |
| JED-SBF (Yang et al.)             | 2019, ACM IH&MMSec, [doi](https://doi.org/10.1145/3335203.3335710)               | sign bits (the cost also suits Huffman mapping)                  | absolute threshold of hearing per coefficient, joined with forward and backward transition probabilities between adjacent QMDCT values, aimed at correlation-based detectors | not stated                                                      | accuracy about 75 % at 320 kbps and 11 kbit/s; 9.54–16.94 % below earlier methods (detector not named)                            | abstract |
| ADE (Yang et al.)                 | 2020, IEEE SPL 27, [doi](https://doi.org/10.1109/LSP.2020.3032875)               | linbits                                                          | two layers of binary STC: first-layer costs from the masking effect, second-layer costs revised after the first layer's changes                                              | not stated                                                      | "resists" handcrafted steganalysis; compared with AHCM, JED-SBF and a linbits method LBM (no numbers in the abstract)             | abstract |
| Multi-domain scheme (Yang et al.) | 2022, Signal Processing 190, [doi](https://doi.org/10.1016/j.sigpro.2021.108332) | linbits and sign bits together                                   | statistical: properties within and between frames; STC over the joined domains                                                                                               | yes: "gets rid of the MP3 encoder", no re-compression           | "significant improvement" in undetectability (no numbers or detector in the abstract); 63.6–76.7 % faster, ≥ 47.4 % more capacity | abstract |
| Adversarial gradient (Yang)       | 2024, EIECS, [doi](https://doi.org/10.1109/eiecs63941.2024.10800065)             | QMDCT (fields not stated)                                        | learned: gradients of a trained deep QMDCT-domain steganalyzer used as costs                                                                                                 | not stated                                                      | evades existing deep MP3 detectors and "generalizes" (no numbers in the abstract)                                                 | abstract |

The 2024 paper lists the adaptive MP3 schemes it knows as EECS-HCM, AHCM, JED-SBF, ADE-LBM and
FES, citing the 2022 scheme among them (its citation context in
[Semantic Scholar](https://api.semanticscholar.org/graph/v1/paper/DOI:10.1016/j.sigpro.2021.108332/citations?fields=contexts)).
No MP3 cost model newer than 2024 was found.

Older MP3 methods have no cost function: MP3Stego hides bits in the parity of the block length
inside the encoder's inner loop; others change the quantization step, window type or Huffman
table index in the encoder, map fixed Huffman code pairs (HCM-Gao 2007, HCM-Yan), or write
linbits or sign bits directly (a 2015 master's thesis)
([EECS, §1](https://doi.org/10.1007/978-3-319-64185-0_16), **full**). A robust MP3 method of 2021
moves the largest MDCT value inside high-energy scalefactor bands; it has no cost function and
aims at surviving re-compression ([SCN 2021](https://doi.org/10.1155/2021/4471117), **abstract**).

### Cost models in AAC and in uncompressed audio

| Method                              | Year, venue                                                                                                                               | Domain and cost                                                                                                                                                            | Read                         |
| ----------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- |
| Zhang, Yi, Zhao                     | 2020, MTAP 79, [doi](https://doi.org/10.1007/s11042-020-09344-0)                                                                          | AAC QMDCT; a uniform-embedding distortion (the idea of JPEG's UED) joined with the psychoacoustic masking threshold; STC; detection error > 24.78 % at 3.70 kbps, 128 kbps | abstract, via index listings |
| SofMvD (Ren, Cai, Wang)             | 2021, JISA 59, [doi](https://doi.org/10.1016/j.jisa.2021.102863)                                                                          | AAC QMDCT; Huffman codeword statistics, correlation between neighbouring frames and frequency masking; STC; about 12 kbps; said to extend to MP3                           | abstract, via index listings |
| Zhang, Li, Tian                     | 2023, Comput. Electr. Eng. 106, [doi](https://doi.org/10.1016/j.compeleceng.2023.108580)                                                  | AAC small-valued QMDCT anchored on audio beats; new distortion; STC                                                                                                        | abstract, via index listings |
| Shen et al.                         | 2025, CSEE, [doi](https://doi.org/10.1109/csee64583.2025.00009)                                                                           | AAC small-value region; light cost from bit level, value and codeword length; ternary STC                                                                                  | abstract                     |
| Luo, Zhang, Li                      | 2017, IWDW, [doi](https://doi.org/10.1007/978-3-319-64185-0_14)                                                                           | PCM samples; ±1 costs from the size and sign of a residual signal, "based on" AAC (how, the abstract does not say); STC                                                    | abstract, via index listings |
| Yang et al. (GAN) / Wu et al. (IAA) | 2020, ICASSP, [doi](https://doi.org/10.1109/ICASSP40776.2020.9054397) / 2020, IEEE TIFS, [doi](https://doi.org/10.1109/TIFS.2019.2963764) | PCM samples; costs learned by a GAN / updated by iterated adversarial attacks on CNN detectors                                                                             | abstract                     |
| GAIE-MAS (Su et al.)                | 2024, IEEE TIFS, [doi](https://doi.org/10.1109/TIFS.2024.3417268)                                                                         | PCM samples; weighted DCT energy per segment, micro-amplitude samples kept wet                                                                                             | abstract                     |

## Do J-UNIWARD or J-MiPOD carry over?

### What has been published (evidence)

No cost model for MP3, AAC or any other audio was found that carries J-UNIWARD's idea, the change
of directional wavelet residuals of the decoded signal relative to their size
([Holub et al. 2014](https://doi.org/10.1186/1687-417X-2014-1)), or MiPOD's, a Gaussian model of
each element and the Fisher information of its change
([Sedighi et al. 2016](https://doi.org/10.1109/TIFS.2015.2486744); J-MiPOD,
[Cogranne et al. 2020](https://doi.org/10.1145/3369412.3395075) and
[2022](https://doi.org/10.1109/TIFS.2021.3111713)), under any name; nor S-UNIWARD, HILL or MiPOD
run on PCM samples. Searched: Crossref, OpenAlex and arXiv for the names and for "wavelet relative
distortion", "Fisher information", "Gaussian cover", "model-based" and "minimizing detectability"
with audio, speech, music, MP3 and AAC; and every work OpenAlex lists as citing J-UNIWARD, MiPOD
or J-MiPOD whose title names audio, speech, sound, music, MP3, AAC or voice (about 30 titles,
none of them such a model). Absence from these indexes is not proof. Nothing was therefore
measured, and there is no comparison with the MP3 costs.

What exists instead, by family:

- perceptual: hearing threshold or masking (EECS, AHCM, ADE; the AAC costs of 2020 and 2021);
- statistical: transition probabilities between neighbours, correlations between frames
  (JED-SBF, the 2022 scheme, SofMvD);
- a JPEG idea carried over: UED's uniform embedding, in AAC (2020);
- residual or energy heuristics on PCM, the closest in spirit to UNIWARD or HILL but without
  wavelets or relative change: the size and sign of a residual
  ([Luo et al. 2017](https://doi.org/10.1007/978-3-319-64185-0_14)), a frame complexity from
  the residual after an adaptive convolution kernel
  ([Zhang et al. 2020](https://doi.org/10.1109/ICC40277.2020.9148992), code in
  [Audio-Complexity](https://github.com/CAPZXY/Audio-Complexity)), weighted DCT energy with tiny
  samples kept wet ([GAIE-MAS 2024](https://doi.org/10.1109/TIFS.2024.3417268)), all **abstract**;
- learned: GAN costs (2020); iterated adversarial attacks that start from flat or random costs
  and report beating earlier adaptive and non-adaptive methods against CNN detectors
  ([IAA 2020](https://doi.org/10.1109/TIFS.2019.2963764), **abstract**); adversarial gradients
  for MP3 (2024).

The EECS authors argue that image costs cannot be used directly because hearing differs from
sight ([EECS, §1](https://doi.org/10.1007/978-3-319-64185-0_16), **full**).

### Would it make sense for signs and linbits? (reasoning, not from the literature)

- **What a change does after decoding.** The decoder dequantizes a value as sign · |x|^(4/3) ·
  step, the step coming from the global gain and the scalefactors (`L3_pow_43` in
  [minimp3](https://github.com/lieff/minimp3/blob/master/minimp3.h)). A sign flip moves it by
  2·|x|^(4/3) steps: 2 at |x| = 1, about 74 at |x| = 15. A linbits change from 16 to 17 moves it
  by about 3.4 steps, some 8 % of the value. Sign flips are small only for small values; linbits
  changes are small relative to their values, which is what a relative (UNIWARD-like) cost
  rewards.
- **UNIWARD-like.** After dequantization the decoder is linear (stereo, reorder, alias
  reduction, IMDCT, overlap-add, polyphase synthesis), so one QMDCT change adds a fixed waveform
  per block type and line, scaled by the step, as one DCT change adds a fixed 8×8 pattern in
  JPEG. The granule plays the block; time and frequency of a decoded time–frequency
  representation, or the scales of a 1-D wavelet bank, play the directions; M/S stereo spreads a
  change over both channels. The filtered waveforms can be precomputed per block type and line,
  as J-UNIWARD precomputes them per DCT mode; a site's cost is then a sum over its support of
  the filtered waveform's size relative to the cover's residual.
- **What it would cost.** One full decode to PCM, a residual filter bank, and per site a support
  of one to two thousand samples per filter (a long-block line spreads over about two granules
  after synthesis), against J-UNIWARD's 23 × 23 × 3 per coefficient. A 4-minute stereo file has
  about 21 million lines (38.28 frames a second, two granules, two channels, 576 lines;
  [frame rate](https://arxiv.org/abs/1710.01230)), of which only the non-zero ones carry signs:
  the same order as the 12 million luminance coefficients of a 12-megapixel photo, so the cost
  should be of J-UNIWARD's order on a large photo, probably several times more.
- **MiPOD-like.** A variance per value could come from its time–frequency neighbourhood in the
  dequantized MDCT, or from the noise the masking threshold allows per scalefactor band. The
  model has to be written in the dequantized domain, where the step grows with |x|^(1/3). The ±1
  Gaussian approximation fits linbits changes; it does not fit sign flips, which are large and
  discrete, so the sign channel would need its own model.
- **Which detector it answers.** The strongest MP3 detectors high-pass filter the QMDCT matrix,
  the strongest universal one reads decoded spectrograms (below); a decoded-domain cost sees the
  second directly and the first only indirectly, as J-UNIWARD does with DCT-domain detectors in
  JPEG. Both kinds have to be measured.

## Current MP3 steganalysis

| Detector                  | Year, venue                                                                                                                                                                      | Input                                                                                    | Tested against                                          | Reported result                                                                                                                                   | Read             |
| ------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- | ------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------- |
| WASDN (Wang et al.)       | 2018, ACM IH&MMSec, [doi](https://doi.org/10.1145/3206004.3206011)                                                                                                               | QMDCT matrix, fixed high-pass filter, CNN                                                | HCM-Gao, HCM-Yan, EECS; LAME 128 and 320 kbps           | EECS at 128 kbps: 90.4 % (W = 2) to 54.8 % (W = 5); at 320 kbps 95.4 % to 56.5 %; handcrafted features 50–71 %                                    | full             |
| RHFCN (Wang et al.)       | 2019, ICASSP, [doi](https://doi.org/10.1109/ICASSP.2019.8683626)                                                                                                                 | QMDCT matrix, rich high-pass filters, fully convolutional                                | HCM, EECS                                               | EECS at 128 kbps: 93.3 % (W = 2), 80.4 % (W = 4), 68.5 % (W = 6); at 320 kbps 98.5 %, 88.6 %, 78.7 %; above WASDN and the MDI2 and ADOTP features | full             |
| JPBC (Wang, Yi, Zhao)     | 2020, Information Sciences 512, [doi](https://doi.org/10.1016/j.ins.2019.10.037)                                                                                                 | handcrafted: rich high-pass filters on QMDCT, point-wise and 2×2, 4×4 block correlations | "various" MP3 methods (not named in the abstract)       | accuracy on average more than 20 % above earlier methods                                                                                          | abstract         |
| LMCNN (Zhang et al.)      | IWDW 2019, LNCS 2020, [doi](https://doi.org/10.1007/978-3-030-43575-2_4)                                                                                                         | multiscale CNN                                                                           | unknown                                                 | abstract not available to us                                                                                                                      | none             |
| Spec-ResNet (Ren et al.)  | 2019, [arXiv 1901.06838](https://arxiv.org/abs/1901.06838)                                                                                                                       | spectrograms of the decoded audio, ResNet                                                | MP3Stego; three AAC methods                             | above a Markov feature and a CNN on MP3Stego                                                                                                      | full             |
| MultiSpecNet (Ren et al.) | 2023, IEEE TDSC 20(1), [doi](https://doi.org/10.1109/TDSC.2022.3141121)                                                                                                          | multiscale spectrograms of the decoded audio, deep ResNet                                | several MP3 and AAC methods (not named in the abstract) | above other detectors; spectrogram input beat QMDCT and mel inputs                                                                                | abstract         |
| Tool-oriented detectors   | 2024–2026: [side info](https://doi.org/10.61186/jsdp.21.2.55), [forensic traces](https://doi.org/10.1145/3658664.3659641), [MFCCResNet](https://github.com/stella-ap/MFCCResNet) | side information; file traces; MFCC with an SE-ResNet                                    | MP3Stego, MP3Stegz, Stegonaut                           | 100 % on MP3Stego; YARA rules; 98.38 % at 128 kbps and 5 % rate                                                                                   | abstract, README |

Accuracy here is on balanced cover/stego sets, so 50 % is guessing. W = 1/α is the STC's inverse
relative payload. Payload units differ between papers (W, kbps, relative embedding rate) and so do
datasets, so the numbers are not comparable across rows.

What follows from it:

- The strongest published detectors against adaptive MP3 costs are QMDCT-domain CNNs (RHFCN after
  WASDN) and the JPBC features; their code is public, in TensorFlow 1 and MATLAB
  ([tf_audio_steganalysis](https://github.com/Charleswyt/tf_audio_steganalysis),
  [audio_steganalysis_ml](https://github.com/Charleswyt/audio_steganalysis_ml)).
  MultiSpecNet claims more and is codec-independent, but its abstract does not say which MP3
  methods it was run against; no official code was found.
- Even with costs, EECS was detected at 74.8 % (128 kbps) and 83.2 % (320 kbps) by RHFCN at
  α = 0.2. AHCM reports below 65 % and JED-SBF about 75 %, both at 320 kbps and 11 kbps payload,
  against detectors their abstracts do not name.
- No transformer or other newer network for MP3 was found. Nothing outside the authors' own papers
  tested the 2020 linbits scheme, the 2022 multi-domain scheme or the 2024 adversarial one.
- Covers from different encoders and bitrates are a cover-source mismatch for any detector; for
  audio from different recording devices, mismatch hurt CNN detectors and domain adaptation
  reduced it ([Lin et al. 2021](https://doi.org/10.1109/LSP.2020.3022237), **abstract**).

## Tools that hide data in MP3

A survey of 15 off-the-shelf audio steganography tools ran each one and classified its method
([Marszałek, Bilski 2023](https://doi.org/10.24425/ijet.2023.144340), **full**, CC BY). Eight of
them work with MP3. With the tools outside the survey:

| Tool (version, year)                                | What it does with an MP3                                                                                                                                                                                                                                              | Lengths kept                                | Published detection                                                                                                                                                                                                                                                                                                |
| --------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| MP3Stego (1.1.19, code of 2018)                     | encodes WAV to MP3 and sets the parity of `part2_3_length` in the inner loop, at granules picked by a SHA-1 generator; data zlib-compressed and 3DES-encrypted ([site](https://www.petitcolas.net/steganography/mp3stego/))                                           | it is the encoder                           | with the best feature set, sensitivity ≥ 97.8 % and specificity ≥ 93.6 % at 3.12–100 % of capacity, covers from ten encoders ([Ghasemzadeh 2019](https://doi.org/10.1016/j.ins.2018.12.035), **full**); 100 % from side information ([Soleimani et al. 2024](https://doi.org/10.61186/jsdp.21.2.55), **abstract**) |
| UnderMP3Cover (1.1, 2015)                           | edits an existing MP3: only `global_gain` in the side information, at most one bit per granule (about 76.6 bit/s), message not encrypted                                                                                                                              | yes (fixed-width field)                     | 83.7 % at full capacity, 55.2 % at 12.5 % on a mix of ten encoders; per encoder at full capacity 67.7 % (L3ENC) to 98.2 % (Plugger), 93.6 % with LAME ([Ghasemzadeh 2019](https://doi.org/10.1109/TIFS.2018.2847678), **full**)                                                                                    |
| mp3stegz (1.0, 2008)                                | "empty frame stuffing": finds unused frames in a CBR file and fills them ([survey](https://doi.org/10.24425/ijet.2023.144340)); the project page promises the original size ([SourceForge](https://sourceforge.net/projects/mp3stegz/))                               | file size yes                               | traces and YARA rules ([Dittmann et al. 2024](https://doi.org/10.1145/3658664.3659641), **abstract**); [Khodja 2014](https://doi.org/10.1145/2656434.2656438) (not read)                                                                                                                                           |
| OpenPuff (4.01, 2018)                               | MPEG 1, 2 and 2.5 Layer III, CBR and VBR, all channel modes, tags copied unchanged ([manual](https://embeddedsw.net/doc/OpenPuff_Help_EN.pdf)); the survey says its "MP3op" puts data at the beginning and the end of the compressed signal; which bits, neither says | format and extra bytes kept; bits not known | none found for MP3; its MP4, video and PDF carriers were broken by signatures ([2015](https://doi.org/10.1016/j.diin.2015.02.002), [2018](https://doi.org/10.1016/j.diin.2018.03.003), [2020](https://doi.org/10.1016/j.fsir.2020.100088), **abstract**)                                                           |
| DeepSound (2.0, 2015)                               | takes MP3, APE, FLAC, WMA or WAV and writes WAV, with 1 to 16 LSBs ([survey](https://doi.org/10.24425/ijet.2023.144340))                                                                                                                                              | no: output is WAV                           | fingerprints in its WAV output ([Gong et al. 2020](https://doi.org/10.1016/j.fsir.2020.100075), **abstract**); password hashes extracted by [deepsound2john](https://github.com/openwall/john/blob/bleeding-jumbo/run/deepsound2john.py)                                                                           |
| Camouflage, DeEgger Embedder, Steganos, QuickCrypto | append the data after the audio ("suffix"); QuickCrypto hides it in the LSBs of an appended random block ([survey](https://doi.org/10.24425/ijet.2023.144340))                                                                                                        | no                                          | trailing data after the last frame (our reasoning: trivial)                                                                                                                                                                                                                                                        |
| tamp3r (GitHub, MIT)                                | writes the private bit of each frame header, about five bytes a second; its author calls it "trivially circumvented" ([README](https://github.com/philronan/tamp3r))                                                                                                  | yes                                         | none published                                                                                                                                                                                                                                                                                                     |
| AudioStego (GitHub, MIT, 304 stars)                 | treats any file as WAV and overwrites whole bytes at even spacing after byte 44, which in an MP3 overwrites coded data (`Algorithm.cpp` in [AudioStego](https://github.com/danielcardeenas/AudioStego))                                                               | yes, but frames are damaged                 | none found                                                                                                                                                                                                                                                                                                         |
| mp3stego-lib (PyPI)                                 | decodes and re-encodes, hiding bits in the choice of Huffman table ([README](https://github.com/tomershay100/mp3-steganography-lib))                                                                                                                                  | no: re-encodes                              | none found                                                                                                                                                                                                                                                                                                         |
| Stegonaut                                           | studied with MP3Stego and mp3stegz ([Dittmann et al. 2024](https://doi.org/10.1145/3658664.3659641), **abstract**); method not found                                                                                                                                  | not known                                   | traces and YARA rules (same paper)                                                                                                                                                                                                                                                                                 |

Not MP3 at all: Steghide (JPEG, BMP, WAV, AU; [README](https://github.com/StefanoDeVuono/steghide)),
SilentEye (JPEG, BMP, WAVE; [README](https://github.com/achorein/silenteye)), and Xiao
Steganography, S-Tools 4, Hide4PGP, StegoStick and Invisible Secrets (WAV, VOC; survey).

Use, as far as primary sources show:

- SourceForge download totals to 2026-12-01 ([stats API](https://sourceforge.net/projects/mp3stegz/files/stats/json?start_date=2000-01-01&end_date=2026-12-01)):
  Steghide 754,383 and SilentEye 223,421 (neither takes MP3), StegoStick 15,733, mp3stegz
  14,943, UnderMP3Cover 2,036. MP3Stego, OpenPuff and DeepSound are downloaded from their
  authors' sites, which publish no counts.
- Research datasets of 2024–2026 use MP3Stego, mp3stegz and Stegonaut
  ([Dittmann et al. 2024](https://doi.org/10.1145/3658664.3659641);
  [MFCCResNet](https://github.com/stella-ap/MFCCResNet)).
- General forensic suites: in StegoHound's test on WAV and MP3 files, FTK and Autopsy found the
  files but none of the hidden data ([arXiv 2307.07293](https://arxiv.org/abs/2307.07293),
  **full**).

What the tools teach (our reasoning): every tool that edits an MP3 in place uses one fixed field
(`global_gain`, header bits, frame stuffing) or the encoder's own loop, with no costs, and the
published detectors catch them through side-information statistics and encoder fingerprints. No
tool uses sign bits, linbits, a cost function or an STC; stego-core would change main data only,
which none of them does.

## Detector code

| Detector                                    | Code                                                                                                                                   | Licence    | Framework                                           | What it expects                                                                                                                                                                                       |
| ------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- | ---------- | --------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| WASDN, RHFCN (and Chen-Net for WAV)         | [tf_audio_steganalysis](https://github.com/Charleswyt/tf_audio_steganalysis)                                                           | GPL-3.0    | Python, TensorFlow 1 (`tensorflow-gpu==1.4` pinned) | QMDCT matrices as text files from a closed Windows extractor (`lame_qmdct.exe`), cropped to 200 × 380 (WASDN) or 200 × 450 (RHFCN); papers used 10-s stereo clips encoded by LAME at 128 and 320 kbps |
| JPBC, ADOTP, MDI2, I2C, D2MA, co-occurrence | [audio_steganalysis_ml](https://github.com/Charleswyt/audio_steganalysis_ml)                                                           | none       | MATLAB, SVM and ensemble classifier                 | the same QMDCT text files                                                                                                                                                                             |
| Spec-ResNet, MultiSpecNet, LMCNN            | none found                                                                                                                             | –          | –                                                   | Spec-ResNet's paper gives spectrogram sizes and the network ([arXiv](https://arxiv.org/abs/1901.06838)); MultiSpecNet only in TDSC                                                                    |
| BSNet (time domain)                         | [bsn](https://github.com/dwgoon/bsn)                                                                                                   | Apache-2.0 | PyTorch                                             | WAV, built on TIMIT                                                                                                                                                                                   |
| Lin et al. 2019; their domain adaptation    | [audio_steganalysis](https://github.com/Linyuzhen/audio_steganalysis), [AudioSteganAdpt](https://github.com/Linyuzhen/AudioSteganAdpt) | none       | Keras; Python                                       | WAV                                                                                                                                                                                                   |
| Chen et al. 2017                            | [audio-steganalysis-cnn](https://github.com/bolin-chen/audio-steganalysis-cnn)                                                         | none       | Python                                              | WAV                                                                                                                                                                                                   |
| MFCCResNet                                  | [MFCCResNet](https://github.com/stella-ap/MFCCResNet)                                                                                  | none       | Python                                              | MFCCs of MP3Stego and IH&MMSec 2024 data                                                                                                                                                              |

Licences and repositories as GitHub reports them on 2026-12-06. Can we train them on our own
outputs, as for JPEG (our reasoning)? Yes for the QMDCT networks: our parser yields the QMDCT
matrices, so the closed extractor is not needed; the TensorFlow 1 code is obsolete and the
networks are small, so porting them is the practical way. The papers trained on 22,671 clips
(WASDN) and 33,038 pairs (RHFCN). The repositories without a licence grant no reuse, so they
serve only to check a reimplementation. Spec-ResNet must be rebuilt from its paper; a time-domain
CNN such as BSNet can be run on decoded PCM as a second, decoded-domain detector.

## Recommendation for stego-core

1. **Channels: sign bits and linbits.** Both keep every length and are written in place, as the
   2022 multi-domain scheme does. Signs go to a binary STC; linbits can take ±1 like JPEG
   coefficients. Equal-length Huffman substitution waits: it changes two values at once by a fixed
   table, needs the mapping per table, and is the family the QMDCT CNNs were built to catch.
   Nothing that changes a zero into a non-zero, a codeword length, a table choice or a scalefactor.
2. **First cost: the 2022 statistical model**, because it is the only published one stated to work
   on existing files, with a JED-style form (hearing threshold per line combined with a term from
   the transition probabilities between neighbouring QMDCT values) as the fallback whose
   ingredients the abstract names. Sign flips of large values should be wet or close to it, since
   each moves the value by 2·|x|^(4/3) steps (see above); whether the 2022 scheme limits signs to
   small values is not in its abstract.
3. **Second cost, as a candidate: a UNIWARD-like one** measured on the decoded signal (see above),
   because the strongest universal detector works there, and because J-UNIWARD and J-MiPOD,
   stego-core's JPEG models, both price changes through the decoded pixels. A linbits-only
   MiPOD-like model can follow once the first two are measured.
4. **No adversarial costs** at first: they need a trained network at write time and are tuned to
   one detector.
5. **File level:** recompute `MusicCRC` and the LAME tag CRC when they were correct; leave frame
   CRCs alone (unaffected); keep ID3 and every other byte.

What each option needs:

| Cost model                     | Needs                                                                                                                                            |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| any                            | frame and side-information parser, bit reservoir (`main_data_begin`), scalefactor lengths and Huffman decoding to find each sign and linbits bit |
| hearing threshold (EECS, JED)  | frequency of every line (scalefactor-band tables per sample rate and block type)                                                                 |
| statistical (JED, 2022 scheme) | the QMDCT matrix of all granules; no PCM                                                                                                         |
| masking threshold (AHCM, ADE)  | a psychoacoustic model run on decoded PCM, or an estimate from the scalefactors (the papers' choice is not known)                                |
| UNIWARD-like                   | full decode to PCM (dequantization, stereo, reorder, alias reduction, IMDCT, synthesis) and a residual filter bank                               |
| MiPOD-like                     | dequantized MDCT values and a variance estimator                                                                                                 |
| adversarial                    | a trained deep detector and its gradients at write time                                                                                          |

## Open questions

Nothing below is settled by the literature; each point needs our own measurement.

- **Which published cost is preferable and least detectable**: EECS, AHCM, JED-SBF, ADE, the 2022
  multi-domain scheme or the 2024 adversarial costs. Their own numbers come from different
  datasets, payload units and mostly unnamed detectors, and only EECS was tested by others
  (WASDN, RHFCN). The comparison needs the same covers (real MP3s from several encoders and
  bitrates), the same payloads in bits per non-zero value, the same detectors (RHFCN, WASDN,
  JPBC, a spectrogram ResNet, a time-domain CNN on decoded PCM), and the detection error as the
  measure. Costs built for channels we do not write (EECS's and AHCM's codeword mapping) would be
  carried over to signs and linbits so that costs, not channels, are compared.
- **The missing texts**: the exact formulas and detectors of the 2022 scheme, AHCM, JED-SBF, ADE
  and MultiSpecNet; only abstracts were read. The 2022 full text is needed before the first cost
  is written.
- **The UNIWARD- and MiPOD-style candidates**: whether a decoded-domain UNIWARD-like cost for
  signs and linbits, or a MiPOD-like cost for linbits, beats the statistical costs against the
  QMDCT detectors, the decoded-domain detectors, or both; and whether its running time (see above)
  is acceptable.
- **Keeping lengths is a constraint, not a proof of safety**, as with JPEG writing without shift
  ([writing-without-shift.md](writing-without-shift.md)). It confines changes to the signs of
  non-zero values and the linbits of values of 15 or more, fixed subsets that a targeted detector
  can single out. A changed linbits value may no longer match the Huffman table or global gain an
  encoder would have chosen for it, and side-information consistency is exactly what caught
  MP3Stego and UnderMP3Cover; sign flips leave table choices valid, since the tables code
  magnitudes (our reasoning). Every extra change, such as the rewritten `MusicCRC`, is a trace
  too. Each needs a measurement, including a detector that re-derives the encoder's choices from
  the stego file.
- **Room**: signs and linbits per second at the bitrates and encoders found in real files.
- **Sign structure**: whether sign flips break a regularity of real MDCT spectra (for example sign
  patterns of tonal components across neighbouring lines and granules); a hypothesis, not a
  finding.
- **LAME tags**: how many real MP3s carry one with a correct `MusicCRC`, and what else a tag
  stores that a change could contradict (peak amplitude, ReplayGain).
