use crate::{text::space, J, loads, lzstring};
fn files(text: &str) -> J {
    let mut files = obj!();
    let mut embedded = false;
    let mut seen = false;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let title = line.trim_start_matches('#').trim_end_matches(space);
        if embedded && (line.starts_with('#') || line.starts_with("%%")) {
            embedded = false
        }
        if !seen && line.starts_with('#') &&
                matches!(title," Embedded files"|" Embedded Files") {
            embedded = true;
            seen = true
        }
        if embedded && let Some((id, _)) = line.split_once(':') &&
                        id.len() >= 6 &&
                    id.bytes().all(|b| b.is_ascii_alphanumeric()) &&
                let Some(t) =
                    text[offset + id.len() +
                                        1..].trim_start_matches(space).strip_prefix("[[") {
            let target = t.split([']', '|', '#', '\n']).next().unwrap();
            if !target.is_empty() {
                files.set(id, target.trim_matches(space))
            }
        }
        offset += line.len()
    }
    files
}

pub fn parse(text: &str) -> J {
    // The embedded files section can follow the drawing. Only LF is a
    // line anchor for the two multiline regular expressions in Python.
    let files=files(text);
    let mut drawing=false;
    let mut block=None;
    let mut offset=0;
    for line in text.split_inclusive('\n') {
        let title = line.trim_start_matches('#').trim_end_matches(space);
        if line.starts_with('#') && title == " Drawing" { drawing = true }
        if drawing && block.is_none() && line.ends_with('\n') {
            let k = line.trim_end_matches([' ', '\t', '\n']);
            if matches!(k,"```json"|"```compressed-json") {
                block = Some((offset + line.len(), k == "```compressed-json"))
            }
        } else if let Some((i, compressed)) = block && line.starts_with("```")
            {
            let body = &text[i..offset];
            let raw:std::borrow::Cow<str> =
                if compressed {
                    lzstring::decompress(body).unwrap_or_default().into()
                } else { body.into() };
            if let Ok(mut scene) = loads(raw.as_bytes()) &&
                    matches!(scene["elements"],J::List(_)) {
                let elements=if let J::Dict(m)=&mut scene {std::mem::take(&mut m.iter_mut().find(|x|x.0=="elements").unwrap().1)}else{unreachable!()};
                let bg = &scene["appState"]["viewBackgroundColor"];
                return obj!("scene"=>obj!("elements"=>elements,"appState"=>obj!("viewBackgroundColor"=>if
                        bg.truth(){bg.clone()}else{"#ffffff".into()})),"files"=>files,"error"=>J::Null)
            }
            return obj!("scene"=>J::Null,"files"=>files,"error"=>"the drawing data could not be read")
        }
        offset += line.len()
    }
    obj!("scene"=>J::Null,"files"=>files,"error"=>"no drawing data in this file")
}
