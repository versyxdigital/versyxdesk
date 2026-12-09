use base64::{Engine as _, engine::general_purpose::STANDARD};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuacInstruction {
    pub opcode: String,
    pub args: Vec<String>,
    pub raw: String,
}

/// Counts Unicode code points (NOT UTF-8 bytes or UTF-16 code units), matching Apache Guacamole wire lengths.
pub fn code_point_length(s: &str) -> usize {
    s.chars().count()
}

pub fn encode_instruction(opcode: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(opcode.len() + args.len() * 8 + 8);
    out.push_str(&code_point_length(opcode).to_string());
    out.push('.');
    out.push_str(opcode);
    for arg in args {
        out.push(',');
        out.push_str(&code_point_length(arg).to_string());
        out.push('.');
        out.push_str(arg);
    }
    out.push(';');
    out
}

pub fn encode_instruction_owned<I, S>(opcode: &str, args: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut out = String::with_capacity(opcode.len() + 32);
    out.push_str(&code_point_length(opcode).to_string());
    out.push('.');
    out.push_str(opcode);
    for arg in args {
        let s = arg.as_ref();
        out.push(',');
        out.push_str(&code_point_length(s).to_string());
        out.push('.');
        out.push_str(s);
    }
    out.push(';');
    out
}

#[derive(Debug, Default)]
pub struct GuacParser {
    buffer: String,
}

impl GuacParser {
    pub fn new() -> Self {
        Self {
            buffer: String::new(),
        }
    }

    pub fn receive(&mut self, chunk: &str) -> Vec<GuacInstruction> {
        self.buffer.push_str(chunk);
        let mut instructions = Vec::new();
        let bytes = self.buffer.as_bytes();
        let mut cursor = 0usize;

        while cursor < bytes.len() {
            let start_of_instruction = cursor;
            let mut elements: Vec<String> = Vec::new();
            let mut incomplete = false;

            loop {
                let rest = &self.buffer[cursor..];
                let Some(rel_dot) = rest.find('.') else {
                    incomplete = true;
                    break;
                };
                let dot_idx = cursor + rel_dot;
                let len_str = &self.buffer[cursor..dot_idx];
                let Ok(expected_cp) = len_str.parse::<usize>() else {
                    if let Some(rel_semi) = self.buffer[cursor..].find(';') {
                        cursor += rel_semi + 1;
                        elements.clear();
                        break;
                    } else {
                        self.buffer.clear();
                        return instructions;
                    }
                };

                let value_start = dot_idx + 1;
                if value_start > self.buffer.len() {
                    incomplete = true;
                    break;
                }

                let tail = &self.buffer[value_start..];
                let mut cp_read = 0usize;
                let mut byte_offset = 0usize;
                for ch in tail.chars() {
                    if cp_read == expected_cp {
                        break;
                    }
                    cp_read += 1;
                    byte_offset += ch.len_utf8();
                }

                if cp_read < expected_cp {
                    incomplete = true;
                    break;
                }

                let term_idx = value_start + byte_offset;
                if term_idx >= self.buffer.len() {
                    incomplete = true;
                    break;
                }

                let value = self.buffer[value_start..term_idx].to_string();
                let terminator = self.buffer.as_bytes()[term_idx];
                elements.push(value);
                cursor = term_idx + 1;

                if terminator == b';' {
                    if !elements.is_empty() {
                        let opcode = elements.remove(0);
                        instructions.push(GuacInstruction {
                            opcode,
                            args: elements,
                            raw: self.buffer[start_of_instruction..cursor].to_string(),
                        });
                    }
                    break;
                } else if terminator == b',' {
                    continue;
                } else if let Some(rel_semi) = self.buffer[cursor..].find(';') {
                    cursor += rel_semi + 1;
                    break;
                } else {
                    incomplete = true;
                    break;
                }
            }

            if incomplete {
                self.buffer = self.buffer[start_of_instruction..].to_string();
                return instructions;
            }
        }

        self.buffer.clear();
        instructions
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
    }
}

pub fn encode_image_stream(
    stream_index: i32,
    layer: i32,
    mime_type: &str,
    x: i32,
    y: i32,
    image_bytes: &[u8],
    chunk_bytes: usize,
) -> Vec<String> {
    let chunk_size = chunk_bytes.max(1);
    let mut out = Vec::new();
    let s_idx = stream_index.to_string();
    let l_idx = layer.to_string();
    let x_str = x.to_string();
    let y_str = y.to_string();
    // Composite mode 12 = GUAC_COMP_SRC
    out.push(encode_instruction(
        "img",
        &[&s_idx, "12", &l_idx, mime_type, &x_str, &y_str],
    ));
    for chunk in image_bytes.chunks(chunk_size) {
        let encoded = STANDARD.encode(chunk);
        out.push(encode_instruction("blob", &[&s_idx, &encoded]));
    }
    out.push(encode_instruction("end", &[&s_idx]));
    out
}

pub fn encode_clipboard_stream(stream_index: i32, text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let s_idx = stream_index.to_string();
    let mut out = vec![encode_instruction("clipboard", &[&s_idx, "text/plain"])];
    for chunk in bytes.chunks(4096) {
        let encoded = STANDARD.encode(chunk);
        out.push(encode_instruction("blob", &[&s_idx, &encoded]));
    }
    out.push(encode_instruction("end", &[&s_idx]));
    out
}
