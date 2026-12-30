//! Writes a model as one GGUF file, which Ollama, llama.cpp and LM Studio read.
//! A trained add-on is worked into the weights.

use crate::{
    Config, Tokenizer,
    adapter::{Adapter, Lora},
    model::{biases, head_norms},
    quant::Format,
    tensors::{Checkpoint, Matrix},
    tokenizer::Marks,
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};

const ALIGN: usize = 32;

/// The described values at the start of a GGUF file.
#[derive(Default)]
struct Facts {
    count: u64,
    raw: Vec<u8>,
}

fn text(out: &mut Vec<u8>, s: &str) {
    out.extend((s.len() as u64).to_le_bytes());
    out.extend(s.as_bytes());
}

impl Facts {
    fn add(&mut self, key: &str, kind: u32, value: &[u8]) {
        self.count += 1;
        text(&mut self.raw, key);
        self.raw.extend(kind.to_le_bytes());
        self.raw.extend(value);
    }

    fn number(&mut self, key: &str, v: usize) -> Result<()> {
        self.add(key, 4, &u32::try_from(v)?.to_le_bytes());
        Ok(())
    }

    fn float(&mut self, key: &str, v: f32) {
        self.add(key, 6, &v.to_le_bytes());
    }

    fn text(&mut self, key: &str, v: &str) {
        let mut raw = Vec::new();
        text(&mut raw, v);
        self.add(key, 8, &raw);
    }

    fn texts(&mut self, key: &str, all: &[String]) {
        let mut raw = 8u32.to_le_bytes().to_vec();
        raw.extend((all.len() as u64).to_le_bytes());
        for s in all {
            text(&mut raw, s);
        }
        self.add(key, 9, &raw);
    }

    fn numbers(&mut self, key: &str, all: &[i32]) {
        let mut raw = 5u32.to_le_bytes().to_vec();
        raw.extend((all.len() as u64).to_le_bytes());
        raw.extend(all.iter().flat_map(|v| v.to_le_bytes()));
        self.add(key, 9, &raw);
    }
}

enum Data<'a> {
    Vector(Vec<f32>),
    Matrix {
        from: Matrix,
        addon: Option<(&'a Lora, f32)>,
        format: Format,
        /// Heads whose two halves must be interleaved, or 0
        weave: usize,
    },
}

impl Data<'_> {
    fn size(&self) -> usize {
        match self {
            Self::Vector(v) => 4 * v.len(),
            Self::Matrix { from, format, .. } => format.stride(from.cols) * from.rows,
        }
    }

    /// Shape with the fastest changing size first, and the number format.
    fn shape(&self) -> (Vec<usize>, u32) {
        match self {
            Self::Vector(v) => (vec![v.len()], 0),
            Self::Matrix { from, format, .. } => {
                let kind = match format {
                    Format::Full => 30,
                    Format::Eight => 8,
                    Format::Four => 2,
                };
                (vec![from.cols, from.rows], kind)
            }
        }
    }

    fn write(&self, out: &mut dyn Write) -> Result<()> {
        match self {
            Self::Vector(v) => {
                for v in v {
                    out.write_all(&v.to_le_bytes())?;
                }
            }
            Self::Matrix {
                from,
                addon,
                format,
                weave,
            } => {
                let raw = from.rewrite(*format, *addon)?;
                if *weave == 0 {
                    out.write_all(&raw)?;
                    return Ok(());
                }
                // For Llama, readers of this format rotate neighbouring pairs,
                // while published weights pair the two halves of a head.
                let d = from.rows / weave;
                let stride = format.stride(from.cols);
                for row in 0..from.rows {
                    let (head, i) = (row / d, row % d);
                    let source = head * d + i / 2 + i % 2 * (d / 2);
                    out.write_all(&raw[source * stride..(source + 1) * stride])?;
                }
            }
        }
        Ok(())
    }
}

fn json(path: &Path) -> Result<Value> {
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("reading {}", path.display()))
}

/// What follows "assistant" when a model answers: models that can think aloud
/// first are told that this is done, as in `chat`.
fn quiet(t: &Tokenizer) -> &'static str {
    if t.special_id("<think>").is_some() {
        "<think>\n\n</think>\n\n"
    } else {
        ""
    }
}

/// The conversation layout of this engine, in the template language of GGUF.
/// The published template can differ: it may let the model think aloud, which
/// a worker's training never showed.
fn layout(t: &Tokenizer) -> String {
    if t.marks == Marks::DeepSeek {
        let (begin, end) = (t.marks.start(), t.marks.end());
        return format!(
            "{{{{ '{begin}' }}}}{{% for m in messages %}}{{% if m['role'] == 'system' %}}{{{{ m['content'] }}}}\
             {{% elif m['role'] == 'user' %}}{{{{ '<｜User｜>' + m['content'] }}}}{{% else %}}{{{{ \
             '<｜Assistant｜>' + m['content'] + '{end}' }}}}{{% endif %}}{{% endfor %}}\
             {{% if add_generation_prompt %}}{{{{ '<｜Assistant｜>{}' }}}}{{% endif %}}",
            quiet(t).replace('\n', "\\n")
        );
    }
    let about = match t.usual_about.as_str() {
        "" => String::new(),
        about => format!(
            "{{% if messages[0]['role'] != 'system' %}}<|im_start|>system\n{about}<|im_end|>\n{{% endif %}}"
        ),
    };
    format!(
        "{about}{{% for m in messages %}}{{{{ '<|im_start|>' + m['role'] + '\\n' + m['content'] + \
         '<|im_end|>\\n' }}}}{{% endfor %}}{{% if add_generation_prompt %}}{{{{ \
         '<|im_start|>assistant\\n{}' }}}}{{% endif %}}",
        quiet(t).replace('\n', "\\n")
    )
}

fn vocabulary(t: &Tokenizer, raw: &Value, c: &Config, facts: &mut Facts) -> Result<()> {
    anyhow::ensure!(
        !c.is_stretched() && t.marks != Marks::Llama3,
        "models of the Llama 3 kind cannot be exported yet"
    );
    let wrong = "this tokenizer cannot be exported";
    let mut names: Vec<String> = (0..c.vocab_size).map(|i| format!("[PAD{i}]")).collect();
    let mut kinds = vec![5; c.vocab_size]; // unused
    let mut put = |id: &Value, name: &str, kind| -> Result<()> {
        let id = usize::try_from(id.as_u64().context(wrong)?)?;
        *names.get_mut(id).context(wrong)? = name.to_string();
        kinds[id] = kind;
        Ok(())
    };
    for (name, id) in raw["model"]["vocab"].as_object().context(wrong)? {
        put(id, name, 1)?;
    }
    for a in raw["added_tokens"].as_array().context(wrong)? {
        let control = a["special"].as_bool().unwrap_or(false);
        let name = a["content"].as_str().context(wrong)?;
        put(&a["id"], name, if control { 3 } else { 4 })?;
    }
    let merges = raw["model"]["merges"].as_array().context(wrong)?;
    let merges: Vec<String> = merges
        .iter()
        .map(|m| match m {
            Value::String(s) => Some(s.clone()),
            pair => Some(format!("{} {}", pair[0].as_str()?, pair[1].as_str()?)),
        })
        .collect::<Option<_>>()
        .context(wrong)?;
    facts.text("tokenizer.ggml.model", "gpt2");
    facts.text(
        "tokenizer.ggml.pre",
        if t.lone_digits { "smollm" } else { "qwen2" },
    );
    facts.texts("tokenizer.ggml.tokens", &names);
    facts.numbers("tokenizer.ggml.token_type", &kinds);
    facts.texts("tokenizer.ggml.merges", &merges);
    let end = t.special_id(t.marks.end()).context(wrong)? as usize;
    facts.number("tokenizer.ggml.eos_token_id", end)?;
    let pad = t.special_id("<|endoftext|>").map_or(end, |id| id as usize);
    facts.number("tokenizer.ggml.padding_token_id", pad)?;
    facts.add("tokenizer.ggml.add_bos_token", 7, &[0]);
    facts.text("tokenizer.chat_template", &layout(t));
    Ok(())
}

/// Write the model in `dir` to `path`. `format` is that of the large matrices;
/// with 4 bits, the word table keeps 8, because every answer passes through it.
pub fn write(
    dir: &Path,
    adapter: Option<&Adapter>,
    format: Format,
    name: &str,
    path: &Path,
) -> Result<()> {
    let model = Parts {
        config: &Config::load(dir)?,
        weights: &Checkpoint::open_dir(dir)?,
        tokenizer: &Tokenizer::load(&dir.join("tokenizer.json"))?,
        words: &json(&dir.join("tokenizer.json"))?,
    };
    ensure!(!path.exists(), "{} already exists", path.display());
    let temporary = path.with_extension("partial");
    let result = (|| {
        let mut out = BufWriter::new(File::create(&temporary)?);
        write_to(&model, adapter, format, name, &mut out)?;
        out.into_inner()?.sync_all()?;
        std::fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// A model from wherever it is kept
pub struct Parts<'a> {
    pub config: &'a Config,
    pub weights: &'a Checkpoint,
    pub tokenizer: &'a Tokenizer,
    /// What is in tokenizer.json
    pub words: &'a Value,
}

/// Like `write`, for places without a disk.
pub fn write_to(
    model: &Parts,
    adapter: Option<&Adapter>,
    format: Format,
    name: &str,
    out: &mut dyn Write,
) -> Result<()> {
    let (c, w) = (model.config, model.weights);
    if let Some(a) = adapter {
        a.check(c)?;
    }
    let (h, d, ff) = (c.hidden_size, c.head_dim, c.intermediate_size);
    let (q, kv) = (c.num_attention_heads * d, c.num_key_value_heads * d);
    let table = |name: &str| -> Result<Data> {
        Ok(Data::Matrix {
            from: w.matrix(name, c.vocab_size, h)?,
            addon: None,
            format: format.for_words(),
            weave: 0,
        })
    };
    let mut all = vec![
        (
            "token_embd.weight".to_string(),
            table("model.embed_tokens.weight")?,
        ),
        (
            "output_norm.weight".into(),
            Data::Vector(w.vector("model.norm.weight", h)?),
        ),
    ];
    if !c.tie_word_embeddings {
        all.push(("output.weight".into(), table("lm_head.weight")?));
    }
    for i in 0..c.num_hidden_layers {
        let mut put = |to: &str, data| all.push((format!("blk.{i}.{to}"), data));
        for (from, to) in [
            ("input_layernorm", "attn_norm.weight"),
            ("post_attention_layernorm", "ffn_norm.weight"),
        ] {
            let v = w.vector(&format!("model.layers.{i}.{from}.weight"), h)?;
            put(to, Data::Vector(v));
        }
        if let Some([q, k]) = head_norms(w, c, i)? {
            put("attn_q_norm.weight", Data::Vector(q));
            put("attn_k_norm.weight", Data::Vector(k));
        }
        if let Some([q, k, v]) = biases(w, c, i)? {
            put("attn_q.bias", Data::Vector(q));
            put("attn_k.bias", Data::Vector(k));
            put("attn_v.bias", Data::Vector(v));
        }
        let weave = |heads| if c.model_type == "llama" { heads } else { 0 };
        for (slot, (from, to, rows, cols, weave)) in [
            (
                "self_attn.q_proj",
                "attn_q",
                q,
                h,
                weave(c.num_attention_heads),
            ),
            (
                "self_attn.k_proj",
                "attn_k",
                kv,
                h,
                weave(c.num_key_value_heads),
            ),
            ("self_attn.v_proj", "attn_v", kv, h, 0),
            ("self_attn.o_proj", "attn_output", h, q, 0),
            ("mlp.gate_proj", "ffn_gate", ff, h, 0),
            ("mlp.up_proj", "ffn_up", ff, h, 0),
            ("mlp.down_proj", "ffn_down", h, ff, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let data = Data::Matrix {
                from: w.matrix(&format!("model.layers.{i}.{from}.weight"), rows, cols)?,
                addon: adapter.map(|a| (&a.layers[i][slot], a.scale())),
                format,
                weave,
            };
            put(&format!("{to}.weight"), data);
        }
    }

    let mut facts = Facts::default();
    let kind = c.model_type.as_str();
    facts.text("general.architecture", kind);
    facts.text("general.name", name);
    facts.number("general.quantization_version", 2)?;
    let file_type = match format {
        Format::Full => 32,
        Format::Eight => 7,
        Format::Four => 2,
    };
    facts.number("general.file_type", file_type)?;
    for (key, v) in [
        ("block_count", c.num_hidden_layers),
        ("context_length", c.max_position_embeddings),
        ("embedding_length", h),
        ("feed_forward_length", ff),
        ("attention.head_count", c.num_attention_heads),
        ("attention.head_count_kv", c.num_key_value_heads),
        ("attention.key_length", d),
        ("attention.value_length", d),
        ("rope.dimension_count", d),
        ("vocab_size", c.vocab_size),
    ] {
        facts.number(&format!("{kind}.{key}"), v)?;
    }
    facts.float(
        &format!("{kind}.attention.layer_norm_rms_epsilon"),
        c.rms_norm_eps,
    );
    facts.float(&format!("{kind}.rope.freq_base"), c.rope_theta as f32);
    vocabulary(model.tokenizer, model.words, c, &mut facts)?;

    let mut head = b"GGUF".to_vec();
    head.extend(3u32.to_le_bytes());
    head.extend((all.len() as u64).to_le_bytes());
    head.extend(facts.count.to_le_bytes());
    head.extend(facts.raw);
    let mut at = 0usize;
    for (name, data) in &all {
        text(&mut head, name);
        let (shape, kind) = data.shape();
        head.extend((shape.len() as u32).to_le_bytes());
        head.extend(shape.iter().flat_map(|n| (*n as u64).to_le_bytes()));
        head.extend(kind.to_le_bytes());
        head.extend((at as u64).to_le_bytes());
        at = (at + data.size()).next_multiple_of(ALIGN);
    }
    head.resize(head.len().next_multiple_of(ALIGN), 0);

    out.write_all(&head)?;
    for (_, data) in &all {
        data.write(out)?;
        let size = data.size();
        out.write_all(&[0; ALIGN][..size.next_multiple_of(ALIGN) - size])?;
    }
    Ok(())
}

/// What Ollama needs to know beside the weights: the same conversation layout
/// and the same temperature that this engine uses. With Ollama's own, higher
/// temperature a worker sometimes gives a wrong answer to what it learned.
pub fn modelfile(dir: &Path, weights: &str) -> Result<String> {
    let t = Tokenizer::load(&dir.join("tokenizer.json"))?;
    let quiet = quiet(&t);
    let system = if t.usual_about.is_empty() {
        String::new()
    } else {
        format!("SYSTEM \"\"\"{}\"\"\"\n", t.usual_about)
    };
    if t.marks == Marks::DeepSeek {
        let (begin, end) = (t.marks.start(), t.marks.end());
        return Ok(format!(
            r#"FROM ./{weights}
{system}TEMPLATE """{begin}{{{{- if .System }}}}{{{{ .System }}}}{{{{- end }}}}{{{{- range $i, $m := .Messages }}}}{{{{- if eq .Role "user" }}}}<｜User｜>{{{{ .Content }}}}{{{{- else if eq .Role "assistant" }}}}<｜Assistant｜>{{{{ .Content }}}}{end}{{{{- end }}}}{{{{- end }}}}<｜Assistant｜>{quiet}"""
PARAMETER temperature 0
PARAMETER stop "{end}"
"#
        ));
    }
    Ok(format!(
        r#"FROM ./{weights}
{system}TEMPLATE """{{{{- if .System }}}}<|im_start|>system
{{{{ .System }}}}<|im_end|>
{{{{ end }}}}{{{{- range $i, $m := .Messages }}}}{{{{- if eq .Role "user" }}}}<|im_start|>user
{{{{ .Content }}}}<|im_end|>
{{{{ else if eq .Role "assistant" }}}}<|im_start|>assistant
{{{{ .Content }}}}<|im_end|>
{{{{ end }}}}{{{{- end }}}}<|im_start|>assistant
{quiet}"""
PARAMETER temperature 0
PARAMETER stop "<|im_end|>"
PARAMETER stop "<|endoftext|>"
"#
    ))
}
