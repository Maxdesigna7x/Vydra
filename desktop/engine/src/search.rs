use half::f16;
use memmap2::Mmap;
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

#[derive(Debug, Clone, Deserialize)]
pub struct ClassSlice {
    pub start: usize,
    pub end: usize,
    #[serde(default)]
    pub prototype_threshold: serde_json::Value,
    #[serde(default)]
    pub prototype_source: String,
}

#[derive(Debug, Clone)]
pub enum VectorDtype {
    F16,
    F32,
}

pub struct NpyMatrix {
    mmap: Mmap,
    data_offset: usize,
    pub rows: usize,
    pub cols: usize,
    pub dtype: VectorDtype,
}

impl NpyMatrix {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Failed to open {:?}: {}", path, e))?;
        let mmap = unsafe { Mmap::map(&file) }.map_err(|e| format!("mmap failed: {}", e))?;
        if mmap.len() < 10 || &mmap[0..6] != b"\x93NUMPY" {
            return Err(format!("Invalid .npy magic in {:?}", path));
        }
        let major = mmap[6];
        let (header_len, header_start) = if major == 1 {
            let len = u16::from_le_bytes([mmap[8], mmap[9]]) as usize;
            (len, 10)
        } else {
            let len = u32::from_le_bytes([mmap[8], mmap[9], mmap[10], mmap[11]]) as usize;
            (len, 12)
        };
        let data_offset = header_start + header_len;
        let header = std::str::from_utf8(&mmap[header_start..data_offset])
            .map_err(|e| format!("Invalid .npy header UTF-8: {}", e))?;

        let dtype = if header.contains("<f2") || header.contains("float16") {
            VectorDtype::F16
        } else if header.contains("<f4") || header.contains("float32") {
            VectorDtype::F32
        } else {
            return Err(format!("Unsupported .npy dtype in header: {}", header));
        };

        let shape_pos = header
            .find("'shape':")
            .ok_or_else(|| format!("Missing shape in .npy header: {}", header))?;
        let after = &header[shape_pos + 8..];
        let lparen = after.find('(').ok_or("Missing '(' in shape")?;
        let rparen = after.find(')').ok_or("Missing ')' in shape")?;
        let dims: Vec<usize> = after[lparen + 1..rparen]
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(|s| s.parse::<usize>().map_err(|e| e.to_string()))
            .collect::<Result<_, _>>()?;
        if dims.len() != 2 {
            return Err(format!("Expected 2D .npy matrix, got {:?}", dims));
        }

        Ok(Self {
            mmap,
            data_offset,
            rows: dims[0],
            cols: dims[1],
            dtype,
        })
    }

    #[inline]
    pub fn as_f16_slice(&self) -> &[f16] {
        let bytes = &self.mmap[self.data_offset..];
        let count = self.rows * self.cols;
        unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const f16, count) }
    }

    #[inline]
    pub fn as_f32_slice(&self) -> &[f32] {
        let bytes = &self.mmap[self.data_offset..];
        let count = self.rows * self.cols;
        unsafe { std::slice::from_raw_parts(bytes.as_ptr() as *const f32, count) }
    }

    /// Exact top-k inner-product search over rows [start..end) using Rayon parallel scan.
    pub fn search_slice_topk(&self, query: &[f32], start: usize, end: usize, k: usize) -> Vec<(f32, usize)> {
        let dim = self.cols;
        debug_assert_eq!(query.len(), dim);
        let n = end.saturating_sub(start);
        if n == 0 || k == 0 {
            return Vec::new();
        }
        let k = k.min(n);

        // Compute scores in parallel across chunks of rows, keeping only local top-k per chunk.
        let chunk_rows = 2048usize;
        let num_chunks = (n + chunk_rows - 1) / chunk_rows;

        let partials: Vec<Vec<(f32, usize)>> = (0..num_chunks)
            .into_par_iter()
            .map(|c| {
                let c_start = start + c * chunk_rows;
                let c_end = (c_start + chunk_rows).min(end);
                let mut best: Vec<(f32, usize)> = Vec::with_capacity(k + 1);
                match self.dtype {
                    VectorDtype::F16 => {
                        let data = self.as_f16_slice();
                        for r in c_start..c_end {
                            let row = &data[r * dim..(r + 1) * dim];
                            let mut acc0 = 0.0f32;
                            let mut acc1 = 0.0f32;
                            let mut acc2 = 0.0f32;
                            let mut acc3 = 0.0f32;
                            let mut j = 0;
                            while j + 4 <= dim {
                                acc0 += row[j].to_f32() * query[j];
                                acc1 += row[j + 1].to_f32() * query[j + 1];
                                acc2 += row[j + 2].to_f32() * query[j + 2];
                                acc3 += row[j + 3].to_f32() * query[j + 3];
                                j += 4;
                            }
                            let mut score = (acc0 + acc1) + (acc2 + acc3);
                            while j < dim {
                                score += row[j].to_f32() * query[j];
                                j += 1;
                            }
                            insert_topk(&mut best, (score, r - start), k);
                        }
                    }
                    VectorDtype::F32 => {
                        let data = self.as_f32_slice();
                        for r in c_start..c_end {
                            let row = &data[r * dim..(r + 1) * dim];
                            let mut acc0 = 0.0f32;
                            let mut acc1 = 0.0f32;
                            let mut acc2 = 0.0f32;
                            let mut acc3 = 0.0f32;
                            let mut j = 0;
                            while j + 4 <= dim {
                                acc0 += row[j] * query[j];
                                acc1 += row[j + 1] * query[j + 1];
                                acc2 += row[j + 2] * query[j + 2];
                                acc3 += row[j + 3] * query[j + 3];
                                j += 4;
                            }
                            let mut score = (acc0 + acc1) + (acc2 + acc3);
                            while j < dim {
                                score += row[j] * query[j];
                                j += 1;
                            }
                            insert_topk(&mut best, (score, r - start), k);
                        }
                    }
                }
                best
            })
            .collect();

        let mut final_best: Vec<(f32, usize)> = Vec::with_capacity(k + 1);
        for chunk_best in partials {
            for item in chunk_best {
                insert_topk(&mut final_best, item, k);
            }
        }
        final_best.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        final_best
    }

    /// Batched exact top-k inner-product search over rows [start..end).
    /// Converts each f16 bank row ONCE into an L1-hot f32 buffer and dots it against all queries
    /// (in tiles of 64 queries) using Rayon parallelism across bank chunks.
    pub fn search_slice_topk_batch(
        &self,
        queries: &[&[f32]],
        start: usize,
        end: usize,
        k: usize,
    ) -> Vec<Vec<(f32, usize)>> {
        let num_q = queries.len();
        if num_q == 0 {
            return Vec::new();
        }
        if num_q == 1 {
            return vec![self.search_slice_topk(queries[0], start, end, k)];
        }
        let dim = self.cols;
        let n = end.saturating_sub(start);
        if n == 0 || k == 0 {
            return vec![Vec::new(); num_q];
        }
        let k = k.min(n);
        let chunk_rows = 2048usize;
        let num_chunks = (n + chunk_rows - 1) / chunk_rows;
        let mut results: Vec<Vec<(f32, usize)>> = vec![Vec::new(); num_q];

        // Process queries in L2-friendly tiles of 64 so all queries stay hot in cache
        let tile_size = 64usize;
        for q_base in (0..num_q).step_by(tile_size) {
            let q_end = (q_base + tile_size).min(num_q);
            let tile_q = &queries[q_base..q_end];
            let tlen = tile_q.len();

            let partials: Vec<Vec<Vec<(f32, usize)>>> = (0..num_chunks)
                .into_par_iter()
                .map(|c| {
                    let c_start = start + c * chunk_rows;
                    let c_end = (c_start + chunk_rows).min(end);
                    let mut bests: Vec<Vec<(f32, usize)>> =
                        (0..tlen).map(|_| Vec::with_capacity(k + 1)).collect();
                    let mut row_buf = vec![0.0f32; dim];

                    match self.dtype {
                        VectorDtype::F16 => {
                            let data = self.as_f16_slice();
                            for r in c_start..c_end {
                                let src = &data[r * dim..(r + 1) * dim];
                                for (dst, &v) in row_buf.iter_mut().zip(src.iter()) {
                                    *dst = v.to_f32();
                                }
                                let local_idx = r - start;
                                for (qi, q) in tile_q.iter().enumerate() {
                                    let score = dot_f32(&row_buf, q);
                                    insert_topk(&mut bests[qi], (score, local_idx), k);
                                }
                            }
                        }
                        VectorDtype::F32 => {
                            let data = self.as_f32_slice();
                            for r in c_start..c_end {
                                let row = &data[r * dim..(r + 1) * dim];
                                let local_idx = r - start;
                                for (qi, q) in tile_q.iter().enumerate() {
                                    let score = dot_f32(row, q);
                                    insert_topk(&mut bests[qi], (score, local_idx), k);
                                }
                            }
                        }
                    }
                    bests
                })
                .collect();

            for qi in 0..tlen {
                let mut merged: Vec<(f32, usize)> = Vec::with_capacity(k + 1);
                for chunk_bests in &partials {
                    for &item in &chunk_bests[qi] {
                        insert_topk(&mut merged, item, k);
                    }
                }
                merged.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                results[q_base + qi] = merged;
            }
        }
        results
    }
}

#[inline]
fn dot_f32(a: &[f32], b: &[f32]) -> f32 {
    let dim = a.len();
    let mut acc0 = 0.0f32;
    let mut acc1 = 0.0f32;
    let mut acc2 = 0.0f32;
    let mut acc3 = 0.0f32;
    let mut acc4 = 0.0f32;
    let mut acc5 = 0.0f32;
    let mut acc6 = 0.0f32;
    let mut acc7 = 0.0f32;
    let mut j = 0;
    while j + 8 <= dim {
        acc0 += a[j] * b[j];
        acc1 += a[j + 1] * b[j + 1];
        acc2 += a[j + 2] * b[j + 2];
        acc3 += a[j + 3] * b[j + 3];
        acc4 += a[j + 4] * b[j + 4];
        acc5 += a[j + 5] * b[j + 5];
        acc6 += a[j + 6] * b[j + 6];
        acc7 += a[j + 7] * b[j + 7];
        j += 8;
    }
    let mut sum = ((acc0 + acc1) + (acc2 + acc3)) + ((acc4 + acc5) + (acc6 + acc7));
    while j < dim {
        sum += a[j] * b[j];
        j += 1;
    }
    sum
}

#[inline]
fn insert_topk(best: &mut Vec<(f32, usize)>, cand: (f32, usize), k: usize) {
    if best.len() < k {
        best.push(cand);
        if best.len() == k {
            best.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
    } else if cand.0 > best[k - 1].0 {
        best[k - 1] = cand;
        let mut i = k - 1;
        while i > 0 && best[i].0 > best[i - 1].0 {
            best.swap(i, i - 1);
            i -= 1;
        }
    }
}

pub struct PrototypeBank {
    pub matrix: NpyMatrix,
    pub cluster_ids: Vec<i32>,
    pub seq_ids: Vec<String>,
    pub slices: HashMap<String, ClassSlice>,
}

fn read_npy_bytes(buf: &[u8]) -> Result<(&str, &[u8]), String> {
    if buf.len() < 10 || &buf[0..6] != b"\x93NUMPY" {
        return Err("Invalid embedded .npy magic".to_string());
    }
    let (hlen, hstart) = if buf[6] == 1 {
        (u16::from_le_bytes([buf[8], buf[9]]) as usize, 10)
    } else {
        (u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]) as usize, 12)
    };
    let header = std::str::from_utf8(&buf[hstart..hstart + hlen]).map_err(|e| e.to_string())?;
    Ok((header, &buf[hstart + hlen..]))
}

fn parse_unicode_npy(header: &str, data: &[u8]) -> Result<Vec<String>, String> {
    // Parse '<U<N>' fixed-width UTF-32LE strings from numpy
    let u_pos = header.find("<U").ok_or_else(|| format!("Expected <U dtype in {}", header))?;
    let rest = &header[u_pos + 2..];
    let end = rest.find('\'').ok_or("Missing closing quote in <U dtype")?;
    let chars_per_str: usize = rest[..end].parse().map_err(|e: std::num::ParseIntError| e.to_string())?;
    let bytes_per_str = chars_per_str * 4;
    if bytes_per_str == 0 || data.len() % bytes_per_str != 0 {
        return Err("Misaligned <U array".to_string());
    }
    let count = data.len() / bytes_per_str;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let slice = &data[i * bytes_per_str..(i + 1) * bytes_per_str];
        let mut s = String::new();
        for chunk in slice.chunks_exact(4) {
            let cp = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if cp == 0 {
                break;
            }
            if let Some(ch) = char::from_u32(cp) {
                s.push(ch);
            }
        }
        out.push(s);
    }
    Ok(out)
}

impl PrototypeBank {
    pub fn open(vec_path: &Path, meta_npz_path: &Path) -> Result<Self, String> {
        let matrix = NpyMatrix::open(vec_path)?;
        let file = File::open(meta_npz_path).map_err(|e| format!("Failed to open {:?}: {}", meta_npz_path, e))?;
        let mut archive = ZipArchive::new(file).map_err(|e| format!("Invalid npz zip: {}", e))?;

        let mut cids_buf = Vec::new();
        archive
            .by_name("cluster_ids.npy")
            .map_err(|e| e.to_string())?
            .read_to_end(&mut cids_buf)
            .map_err(|e| e.to_string())?;
        let (_, cids_data) = read_npy_bytes(&cids_buf)?;
        let cluster_ids: Vec<i32> = cids_data
            .chunks_exact(4)
            .map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();

        let mut sids_buf = Vec::new();
        archive
            .by_name("seq_ids.npy")
            .map_err(|e| e.to_string())?
            .read_to_end(&mut sids_buf)
            .map_err(|e| e.to_string())?;
        let (sids_hdr, sids_data) = read_npy_bytes(&sids_buf)?;
        let seq_ids = parse_unicode_npy(sids_hdr, sids_data)?;

        let mut slices_buf = Vec::new();
        archive
            .by_name("slices_json.npy")
            .map_err(|e| e.to_string())?
            .read_to_end(&mut slices_buf)
            .map_err(|e| e.to_string())?;
        let (slices_hdr, slices_data) = read_npy_bytes(&slices_buf)?;
        let slices_strs = parse_unicode_npy(slices_hdr, slices_data)?;
        let slices: HashMap<String, ClassSlice> =
            serde_json::from_str(&slices_strs[0]).map_err(|e| e.to_string())?;

        Ok(Self {
            matrix,
            cluster_ids,
            seq_ids,
            slices,
        })
    }

    pub fn search_class(&self, class_name: &str, query: &[f32], k: usize) -> Vec<(f32, i32, String)> {
        let Some(sl) = self.slices.get(class_name) else {
            return Vec::new();
        };
        let hits = self.matrix.search_slice_topk(query, sl.start, sl.end, k);
        hits.into_iter()
            .map(|(score, local_idx)| {
                let global_idx = sl.start + local_idx;
                (score, self.cluster_ids[global_idx], self.seq_ids[global_idx].clone())
            })
            .collect()
    }

    pub fn search_class_batch(
        &self,
        class_name: &str,
        queries: &[&[f32]],
        k: usize,
    ) -> Vec<Vec<(f32, i32, String)>> {
        let Some(sl) = self.slices.get(class_name) else {
            return vec![Vec::new(); queries.len()];
        };
        let batch_hits = self.matrix.search_slice_topk_batch(queries, sl.start, sl.end, k);
        batch_hits
            .into_iter()
            .map(|hits| {
                hits.into_iter()
                    .map(|(score, local_idx)| {
                        let global_idx = sl.start + local_idx;
                        (score, self.cluster_ids[global_idx], self.seq_ids[global_idx].clone())
                    })
                    .collect()
            })
            .collect()
    }
}
