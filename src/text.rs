//! Tidying the model's output, and keeping Portuguese in European Portuguese
//! (pt-PT, current spelling) even when the model leans towards Brazilian forms.

/// Brazilian spelling or vocabulary -> European Portuguese. Only unambiguous pairs.
const PT_WORDS: &[(&str, &str)] = &[
    ("contato", "contacto"), ("contatos", "contactos"), ("contatar", "contactar"),
    ("contatei", "contactei"), ("contatou", "contactou"), ("contatado", "contactado"),
    ("registro", "registo"), ("registros", "registos"), ("registrar", "registar"),
    ("registrado", "registado"), ("registrada", "registada"), ("registrei", "registei"),
    ("equipe", "equipa"), ("equipes", "equipas"),
    ("ônibus", "autocarro"), ("celular", "telemóvel"), ("celulares", "telemóveis"),
    ("usuário", "utilizador"), ("usuários", "utilizadores"), ("usuária", "utilizadora"),
    ("usuárias", "utilizadoras"),
    ("banheiro", "casa de banho"), ("geladeira", "frigorífico"), ("xícara", "chávena"),
    ("trem", "comboio"), ("trens", "comboios"), ("café-da-manhã", "pequeno-almoço"),
    ("planejar", "planear"), ("planejamento", "planeamento"), ("planejado", "planeado"),
    ("planejada", "planeada"), ("planejei", "planeei"), ("planejamos", "planeamos"),
    ("recepção", "receção"), ("aspecto", "aspeto"), ("aspectos", "aspetos"),
    ("seção", "secção"), ("seções", "secções"),
    ("econômico", "económico"), ("econômica", "económica"), ("econômicos", "económicos"),
    ("econômicas", "económicas"), ("fenômeno", "fenómeno"), ("fenômenos", "fenómenos"),
    ("gênero", "género"), ("gêneros", "géneros"), ("tênis", "ténis"), ("bebê", "bebé"),
    ("bebês", "bebés"), ("antônio", "antónio"), ("polêmica", "polémica"),
    ("polêmico", "polémico"), ("acadêmico", "académico"), ("acadêmica", "académica"),
    ("anônimo", "anónimo"), ("anônima", "anónima"), ("atômico", "atómico"),
    ("cômodo", "cómodo"), ("crônica", "crónica"), ("amazônia", "amazónia"),
    ("ingênuo", "ingénuo"), ("prêmio", "prémio"), ("prêmios", "prémios"),
    ("gêmeo", "gémeo"), ("gêmeos", "gémeos"), ("quilômetro", "quilómetro"),
    ("quilômetros", "quilómetros"), ("metrô", "metro"), ("sinônimo", "sinónimo"),
    ("eletrônico", "eletrónico"), ("eletrônica", "eletrónica"), ("eletrônicos", "eletrónicos"),
    ("telefônico", "telefónico"), ("telefônica", "telefónica"), ("gênio", "génio"),
    ("higiênico", "higiénico"), ("abdômen", "abdómen"), ("tônico", "tónico"),
    ("cênico", "cénico"), ("ômega", "ómega"), ("harmônico", "harmónico"),
    ("autônomo", "autónomo"), ("autônoma", "autónoma"), ("agronômico", "agronómico"),
    ("astronômico", "astronómico"), ("gastronômico", "gastronómico"),
    ("bônus", "bónus"), ("ônus", "ónus"),
    ("judô", "judo"),
    ("purê", "puré"), ("caratê", "karaté"), 
];

/// Auxiliaries that take "a + infinitive" in pt-PT where pt-BR uses the gerund.
const PT_AUX: &[&str] = &[
    "estou", "estás", "está", "estamos", "estão", "estava", "estavas", "estávamos",
    "estavam", "estive", "esteve", "estivemos", "estiveram", "estar", "esteja", "estejam",
    "continuo", "continua", "continuas", "continuamos", "continuam", "continuar",
    "fico", "ficas", "fica", "ficamos", "ficam", "ficou", "ficar", "ando", "andas",
    "anda", "andamos", "andam", "andava", "andar",
];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-'
}

fn split_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut cur_word = None;
    for c in s.chars() {
        let w = is_word_char(c);
        if cur_word == Some(w) || cur.is_empty() {
            cur.push(c);
        } else {
            out.push(std::mem::take(&mut cur));
            cur.push(c);
        }
        cur_word = Some(w);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn match_case(src: &str, repl: &str) -> String {
    let letters: Vec<char> = src.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1 && letters.iter().all(|c| c.is_uppercase()) {
        return repl.to_uppercase();
    }
    if src.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut cs = repl.chars();
        if let Some(f) = cs.next() {
            return f.to_uppercase().collect::<String>() + cs.as_str();
        }
    }
    repl.to_string()
}

/// "fazendo" -> "fazer", "indo" -> "ir", "pondo" -> "pôr".
fn gerund_to_infinitive(w: &str) -> Option<String> {
    let lw = w.to_lowercase();
    if lw == "pondo" {
        return Some("pôr".into());
    }
    for (end, inf) in [("ando", "ar"), ("endo", "er"), ("indo", "ir")] {
        if let Some(stem) = lw.strip_suffix(end) {
            // "ando"/"vendo" etc. need a real stem; "indo" (going) is the one exception.
            if (stem.is_empty() && lw != "indo") || lw == "lindo" || lw == "bem-vindo" {
                return None;
            }
            return Some(format!("{stem}{inf}"));
        }
    }
    None
}

/// Rewrites Brazilian forms into European Portuguese.
pub fn to_pt_pt(s: &str) -> String {
    let mut t = split_tokens(s);
    // "de fato" -> "de facto"
    for i in 0..t.len() {
        if t[i].to_lowercase() == "fato" && i >= 2 && t[i - 2].to_lowercase() == "de" && t[i - 1] == " " {
            t[i] = match_case(&t[i], "facto");
        }
    }
    // "estou fazendo" -> "estou a fazer"
    for i in 0..t.len() {
        if i >= 2 && t[i - 1] == " " && PT_AUX.contains(&t[i - 2].to_lowercase().as_str()) {
            if let Some(inf) = gerund_to_infinitive(&t[i]) {
                t[i] = format!("a {}", inf);
            }
        }
    }
    for tok in t.iter_mut() {
        let low = tok.to_lowercase();
        if let Some((_, pt)) = PT_WORDS.iter().find(|(br, _)| *br == low) {
            *tok = match_case(tok, pt);
        }
    }
    t.concat()
}

/// Collapses whitespace and drops the bracketed non-speech tags whisper sometimes emits.
pub fn tidy(s: &str) -> String {
    let out = s.to_string();
    // Remove whole tags like [BLANK_AUDIO], [Música], (risos)
    let mut cleaned = String::new();
    let mut rest = out.as_str();
    while let Some(start) = rest.find(['[', '(']) {
        let close = if rest[start..].starts_with('[') { ']' } else { ')' };
        match rest[start..].find(close) {
            Some(end) => {
                let inner = &rest[start + 1..start + end];
                let is_tag = inner.chars().all(|c| c.is_uppercase() || c == '_' || c == ' ')
                    || ["música", "music", "risos", "laughs", "applause", "aplausos", "silence", "silêncio"]
                        .contains(&inner.to_lowercase().as_str());
                cleaned.push_str(&rest[..start]);
                if !is_tag {
                    cleaned.push_str(&rest[start..=start + end]);
                }
                rest = &rest[start + end + 1..];
            }
            None => break,
        }
    }
    cleaned.push_str(rest);
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Phrases whisper is known to invent from silence or noise.
pub fn is_hallucination(s: &str) -> bool {
    let l = s.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    l.is_empty()
        || [
            "thank you", "thanks for watching", "thank you for watching", "you", "bye",
            "obrigado", "obrigada", "legendas pela comunidade amara.org", "tchau",
            "subtitles by the amara.org community", "e aí", "até a próxima",
        ]
        .contains(&l.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pt() {
        assert_eq!(to_pt_pt("Estou fazendo o registro de fato."), "Estou a fazer o registo de facto.");
        assert_eq!(to_pt_pt("O usuário perdeu o celular no ônibus"), "O utilizador perdeu o telemóvel no autocarro");
        assert_eq!(tidy("  [BLANK_AUDIO]  olá   mundo "), "olá mundo");
    }
}
