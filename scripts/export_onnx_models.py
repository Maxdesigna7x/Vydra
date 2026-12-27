#!/usr/bin/env python3
"""Export Vydra MLPs (M1..M6) and encoders (ESM-2 / ProstT5) to ONNX with numerical parity checks."""
from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path

import numpy as np
import torch

PROJECT_ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(PROJECT_ROOT / "vydra_core"))

from model_artifacts import load_class_order, load_runtime_mlp  # noqa: E402


MODEL_NAMES = [
    "M1_L1_viral_vs_cellular",
    "M2_cellular_3_clases",
    "M3_viral_phage_vs_euk",
    "M4_viral_euk_978_clases",
    "M5_phage_structural_vs_non",
    "M6_structural_10_clases",
]


def export_prostt5_mlps(out_dir: Path, verify: bool = True) -> None:
    weights_dir = PROJECT_ROOT / "vydra_core" / "models" / "mlp_weights"
    class_map = load_class_order(PROJECT_ROOT / "vydra_core" / "artifacts" / "label_classes.json")
    heads_dir = out_dir / "heads"
    heads_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "label_classes.json").write_text(json.dumps(class_map, indent=2) + "\n", encoding="utf-8")

    rng = np.random.default_rng(42)
    sample_np = rng.standard_normal((8, 1024), dtype=np.float32)
    sample_np /= np.linalg.norm(sample_np, axis=1, keepdims=True)
    sample_t = torch.from_numpy(sample_np)

    import onnxruntime as ort

    total_bytes = 0
    for name in MODEL_NAMES:
        classes = class_map[name]
        state = torch.load(weights_dir / f"{name}.pth", map_location="cpu", weights_only=True)
        model = load_runtime_mlp(state, len(classes), classes).eval()
        onnx_path = heads_dir / f"{name}.onnx"
        torch.onnx.export(
            model,
            (sample_t,),
            str(onnx_path),
            input_names=["embedding"],
            output_names=["logits"],
            dynamic_axes={"embedding": {0: "batch"}, "logits": {0: "batch"}},
            opset_version=17,
            do_constant_folding=True,
            dynamo=False,
        )
        size = onnx_path.stat().st_size
        total_bytes += size

        if verify:
            with torch.inference_mode():
                pt_out = torch.softmax(model(sample_t), dim=1).numpy()
            sess = ort.InferenceSession(str(onnx_path), providers=["CPUExecutionProvider"])
            ort_logits = sess.run(["logits"], {"embedding": sample_np})[0]
            ort_logits = ort_logits - ort_logits.max(axis=1, keepdims=True)
            ort_out = np.exp(ort_logits) / np.exp(ort_logits).sum(axis=1, keepdims=True)
            max_diff = float(np.abs(pt_out - ort_out).max())
            assert max_diff < 1e-4, f"Parity failed for {name}: max_diff={max_diff}"
            print(f"  [OK] {onnx_path.name}: {size/1e6:.2f} MB (max_prob_diff={max_diff:.2e})")
        else:
            print(f"  [OK] {onnx_path.name}: {size/1e6:.2f} MB")
    print(f"Total ONNX MLPs size: {total_bytes/1e6:.2f} MB")


def export_prostt5_encoder(src_dir: Path, out_dir: Path, fp16: bool = True) -> None:
    from transformers import T5EncoderModel

    enc_dir = out_dir / "encoder"
    enc_dir.mkdir(parents=True, exist_ok=True)
    t0 = time.perf_counter()
    dtype = torch.float16 if fp16 else torch.float32
    print(f"Loading ProstT5 encoder from {src_dir} ({dtype})...")
    model = T5EncoderModel.from_pretrained(src_dir, torch_dtype=dtype, low_cpu_mem_usage=True).eval()

    class EncoderWrapper(torch.nn.Module):
        def __init__(self, enc):
            super().__init__()
            self.enc = enc

        def forward(self, input_ids: torch.Tensor, attention_mask: torch.Tensor) -> torch.Tensor:
            out = self.enc(input_ids=input_ids, attention_mask=attention_mask).last_hidden_state
            mask = attention_mask.unsqueeze(-1).to(out.dtype)
            pooled = (out * mask).sum(dim=1) / torch.clamp(mask.sum(dim=1), min=1e-9)
            return pooled.float()

    wrapper = EncoderWrapper(model).eval()
    dummy_ids = torch.ones((2, 16), dtype=torch.long)
    dummy_mask = torch.ones((2, 16), dtype=torch.long)
    onnx_path = enc_dir / "model.onnx"
    print(f"Exporting ONNX encoder to {onnx_path}...")
    torch.onnx.export(
        wrapper,
        (dummy_ids, dummy_mask),
        str(onnx_path),
        input_names=["input_ids", "attention_mask"],
        output_names=["embedding"],
        dynamic_axes={
            "input_ids": {0: "batch", 1: "seq_len"},
            "attention_mask": {0: "batch", 1: "seq_len"},
            "embedding": {0: "batch"},
        },
        opset_version=17,
        do_constant_folding=True,
        dynamo=False,
    )
    # Copy tokenizer files alongside ONNX encoder
    import shutil
    for fname in ("spiece.model", "tokenizer.json", "tokenizer_config.json", "special_tokens_map.json"):
        src_f = src_dir / fname
        if src_f.is_file():
            shutil.copy2(src_f, enc_dir / fname)
    total = sum(p.stat().st_size for p in enc_dir.iterdir() if p.is_file())
    print(f"Exported ProstT5 ONNX encoder in {time.perf_counter()-t0:.1f}s ({total/1e9:.2f} GB)")


def export_esm_profile(profile_dir: Path, out_dir: Path, fp16: bool = True) -> None:
    """Export an installed ESM-2 profile (encoder + M1..M6 heads + fp16 banks) to ONNX."""
    import shutil
    from torch import nn
    from transformers import EsmModel

    manifest = json.loads((profile_dir / "manifest.json").read_text(encoding="utf-8"))
    dim = int(manifest["dimension"])
    classes_map = json.loads((profile_dir / "labels.json").read_text(encoding="utf-8"))
    out_dir.mkdir(parents=True, exist_ok=True)
    heads_dir = out_dir / "heads"
    heads_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "label_classes.json").write_text(json.dumps(classes_map, indent=2) + "\n", encoding="utf-8")

    dummy_emb = torch.randn((4, dim), dtype=torch.float32)
    for name in MODEL_NAMES:
        classes = classes_map[name]
        layers = nn.Sequential(
            nn.Linear(dim, 512), nn.BatchNorm1d(512), nn.ReLU(), nn.Dropout(0.3),
            nn.Linear(512, 256), nn.BatchNorm1d(256), nn.ReLU(), nn.Dropout(0.2),
            nn.Linear(256, len(classes)),
        )
        wrapper = nn.Module()
        wrapper.layers = layers
        state = torch.load(profile_dir / "heads" / f"{name[:2]}.pt", map_location="cpu", weights_only=True)
        wrapper.load_state_dict(state, strict=True)
        wrapper.eval()
        torch.onnx.export(
            wrapper.layers,
            (dummy_emb,),
            str(heads_dir / f"{name}.onnx"),
            input_names=["embedding"],
            output_names=["logits"],
            dynamic_axes={"embedding": {0: "batch"}, "logits": {0: "batch"}},
            opset_version=17,
            do_constant_folding=True,
            dynamo=False,
        )
        print(f"  [OK] ESM head {name}.onnx")

    enc_dir = out_dir / "encoder"
    enc_dir.mkdir(parents=True, exist_ok=True)
    dtype = torch.float16 if fp16 else torch.float32
    esm = EsmModel.from_pretrained(profile_dir / "encoder", local_files_only=True, add_pooling_layer=False, torch_dtype=dtype, attn_implementation="eager").eval()

    class EsmPoolWrapper(torch.nn.Module):
        def __init__(self, model):
            super().__init__()
            self.embeddings = model.embeddings
            self.rotary_embeddings = model.rotary_embeddings
            self.encoder = model.encoder

        def forward(self, input_ids: torch.Tensor, attention_mask: torch.Tensor) -> torch.Tensor:
            emb = self.embeddings(input_ids=input_ids, attention_mask=attention_mask)
            position_ids = torch.arange(input_ids.size(1), device=input_ids.device).unsqueeze(0)
            pos_emb = self.rotary_embeddings(emb, position_ids)
            ext_mask = (1.0 - attention_mask[:, None, None, :].to(emb.dtype)) * torch.finfo(emb.dtype).min
            hidden = self.encoder(emb, attention_mask=ext_mask, position_embeddings=pos_emb).last_hidden_state
            keep = attention_mask.clone()
            keep[:, 0] = 0
            eos_idx = attention_mask.sum(dim=1) - 1
            keep[torch.arange(input_ids.size(0), device=input_ids.device), eos_idx] = 0
            keep_f = keep.unsqueeze(-1).float()
            return (hidden.float() * keep_f).sum(dim=1) / torch.clamp(keep_f.sum(dim=1), min=1e-9)

    dummy_ids = torch.ones((2, 16), dtype=torch.long)
    dummy_mask = torch.ones((2, 16), dtype=torch.long)
    torch.onnx.export(
        EsmPoolWrapper(esm).eval(),
        (dummy_ids, dummy_mask),
        str(enc_dir / "model.onnx"),
        input_names=["input_ids", "attention_mask"],
        output_names=["embedding"],
        dynamic_axes={"input_ids": {0: "batch", 1: "seq_len"}, "attention_mask": {0: "batch", 1: "seq_len"}, "embedding": {0: "batch"}},
        opset_version=17,
        do_constant_folding=True,
        dynamo=False,
    )
    for fname in ("vocab.txt", "tokenizer_config.json", "special_tokens_map.json"):
        src_f = profile_dir / "encoder" / fname
        if src_f.is_file():
            shutil.copy2(src_f, enc_dir / fname)

    # Convert profile float32 banks to compact float16 banks
    for bank_name in ("Struct_prototypes.npy", "Non_Struct_prototypes.npy", "m4_vectors.npy"):
        src_b = profile_dir / bank_name
        if src_b.is_file():
            arr = np.load(src_b, mmap_mode="r", allow_pickle=False)
            dst_b = out_dir / bank_name.replace(".npy", ".fp16.npy")
            np.save(dst_b, np.asarray(arr, dtype=np.float16))
            print(f"  [OK] {bank_name} -> {dst_b.name} ({dst_b.stat().st_size/1e6:.1f} MB)")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, default=PROJECT_ROOT / "models" / "onnx" / "prostt5")
    parser.add_argument("--prostt5-src", type=Path, default=PROJECT_ROOT / "models" / "prostt5_encoder_fp16")
    parser.add_argument("--esm-profile-dir", type=Path, default=None, help="Export an installed ESM-2 profile directory to ONNX + fp16 banks")
    parser.add_argument("--export-encoder", action="store_true", help="Also export ProstT5 encoder to ONNX")
    parser.add_argument("--no-verify", action="store_true")
    args = parser.parse_args()

    if args.esm_profile_dir is not None:
        export_esm_profile(args.esm_profile_dir, args.out_dir)
        return 0
    export_prostt5_mlps(args.out_dir, verify=not args.no_verify)
    if args.export_encoder:
        export_prostt5_encoder(args.prostt5_src, args.out_dir)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
