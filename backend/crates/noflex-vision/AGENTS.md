# noflex-vision

Each Photos model's pre- and post-processing, and face and pet clustering. Which slot runs which model, and when, is in [`../noflex-server/AGENTS.md`](../noflex-server/AGENTS.md#photo-analysis); the pins and their licenses are in `packaging/photo-models.toml`.

## Faces

- **A face pin is measured with `examples/verify.rs` before it lands**: LFW, CALFW (age) and CPLFW (pose) pairs, through YuNet and `faces::align` as the worker runs them. Add the candidate to its `MODELS` with its `Embedder`. The benchmarks are for local evaluation only: never commit them.
- **Each face model gets its own clustering thresholds** (`FACES` in `noflex-server/src/photos/people.rs`). Set `neighbour` from `verify`'s DBSCAN sweep, 0.05 above the lowest cosine where pairwise precision holds 97% on all three sets, and `join` 0.05 below `neighbour`. Within 0.1 under that cosine DBSCAN chains strangers together and precision falls to nothing, and a library holds far more faces than a benchmark, hence the margin. KP-RPE's are 0.45 and 0.40.
- **KP-RPE is the face model, and is fetched by the operator** (`redistribute = false`): its weights follow WebFace12M's research-only terms. The best model with permissively licensed weights, SFace, is 2.6 points behind it on CALFW and 7.1 on CPLFW, and clusters at under half its recall; every candidate's training data is research-only or unstated ([measurements](#face-models-measured)).

### Face models measured

Measured 2026-12-05 on an AMD Threadripper PRO 5955WX, shared with other builds. Accuracy is ten-fold, each fold judged at the threshold best on the other nine; TAR is the share of same-person pairs above the cosine that one different-person pair in a thousand reaches. No flipped copies are fused, as the worker fuses none, so the figures run below the papers'. YuNet missed 3 of CALFW's 7,156 faces and 123 of CPLFW's 5,984, the same for every model, and a pair with a missed face counts as different. Vec2Face, HyperFace and FaceNet were exported to ONNX from their PyTorch checkpoints. Milliseconds are the embedding alone, over 398 LFW faces; SFace's int8 graph runs slower than its fp32 one on this CPU.

| Model                        | Weights; training data                                     | LFW, accuracy / TAR | CALFW         | CPLFW         | ms a face, 1 / 4 threads | Size   |
| ---------------------------- | ---------------------------------------------------------- | ------------------- | ------------- | ------------- | ------------------------ | ------ |
| KP-RPE ViT-B (pinned)        | MIT; WebFace12M, research only                             | 99.80 / 99.8        | 95.93 / 91.9  | 94.82 / 87.5  | 347 / 126                | 463 MB |
| SFace (OpenCV zoo, 2021dec)  | Apache-2.0; not stated (the paper's are research only)     | 99.48 / 99.0        | 93.32 / 81.8  | 87.73 / 56.3  | 33 / 13                  | 39 MB  |
| SFace int8                   | as SFace                                                   | 99.40 / 99.0        | 92.42 / 78.3  | 87.12 / 49.6  | 74 / 34                  | 10 MB  |
| AuraFace v1 (IResNet-100)    | Apache-2.0; "a commercial dataset", not disclosed          | 99.33 / 98.8        | 92.55 / 69.2  | 85.15 / 42.4  | 240 / 79                 | 261 MB |
| Vec2Face HSFace300K (IR-50)  | MIT; synthetic, from a generator trained on WebFace4M      | 99.07 / 97.8        | 93.20 / 77.9  | 84.47 / 51.0  | 133 / 41                 | 175 MB |
| HyperFace 50k (IR-50)        | MIT; synthetic, from Arc2Face, trained on WebFace42M       | 98.90 / 95.6        | 88.03 / 54.4  | 81.37 / 19.6  | about as Vec2Face        | 174 MB |
| FaceNet (VGGFace2, 160 px)   | MIT; VGGFace2, CC BY-SA 4.0, since withdrawn               | 99.27 / 98.3        | 86.82 / 25.8  | 82.70 / 23.3  | 28 / 12                  | 94 MB  |

DBSCAN's pairwise precision / recall, in percent, over every face of each set, at the `neighbour` the rule above gives each model:

| Model    | `neighbour` | LFW         | CALFW       | CPLFW       |
| -------- | ----------- | ----------- | ----------- | ----------- |
| KP-RPE   | 0.45        | 99.5 / 99.2 | 97.7 / 85.0 | 98.3 / 73.6 |
| SFace    | 0.65        | 99.7 / 78.7 | 97.5 / 32.5 | 98.7 / 9.5  |
| AuraFace | 0.60        | 99.7 / 64.7 | 97.1 / 27.6 | 98.6 / 5.8  |

- On public-domain White House photos (Obama, Biden, a cabinet portrait of 23 faces), KP-RPE puts one person's faces at 0.60–0.98 and everyone else under 0.2; SFace and AuraFace put one person at 0.55–0.97, with strangers up to 0.42 and 0.30.
- Left out unmeasured: InsightFace's models (non-commercial), EdgeFace (CC BY-NC-SA weights), LVFace (Glint360K, non-commercial), AdaFace (Michigan State's license since 2026-12-02), and anything trained on DigiFace-1M, whose license makes trained models non-commercial.
