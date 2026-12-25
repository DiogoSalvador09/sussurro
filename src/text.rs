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
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    drop_stutters(&ellipses(&joined))
}

/// Words people repeat on purpose ("No, no", "Ok, ok", "very very"): never merged.
const MEANT_TWICE: &[&str] = &[
    "no", "não", "nao", "ok", "okay", "yes", "yeah", "sim", "very", "muito", "really", "so", "bem", "ha", "haha",
    "bye", "tchau", "now", "já", "bora", "that", "had", "is", "agora", "go", "vai", "anda",
];

/// Words that end one clause and start the next ("If I click it, it does
/// nothing"): with a comma between them, two in a row are left alone.
const ENDS_AND_STARTS: &[&str] = &["it", "you", "this", "that", "he", "she", "we", "they", "them", "there", "isso", "ele", "ela"];

/// "it, it" -> "it", "When you, when you go" -> "When you go": the same one to
/// three words said twice in a row (a stutter) are written once. The second
/// copy goes; its punctuation stays, so "it, it." ends as "it.".
pub fn drop_stutters(s: &str) -> String {
    let mut words: Vec<String> = s.split_whitespace().map(str::to_string).collect();
    let core = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    let mut changed = true;
    while changed {
        changed = false;
        'scan: for n in (1..=3).rev() {
            let mut i = 0;
            while i + 2 * n <= words.len() {
                let a: Vec<String> = words[i..i + n].iter().map(|w| core(w)).collect();
                let b: Vec<String> = words[i + n..i + 2 * n].iter().map(|w| core(w)).collect();
                let real = a.iter().all(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()));
                // Only a pause or nothing between the copies, not the end of a sentence.
                let joined = !words[i + n - 1].ends_with(['.', '?', '!', ':', ';']);
                let comma = words[i + n - 1].ends_with(',');
                let two_clauses = n == 1 && comma && ENDS_AND_STARTS.contains(&a[0].as_str());
                if real && joined && !two_clauses && a == b && !(n == 1 && MEANT_TWICE.contains(&a[0].as_str())) {
                    let tail: String = words[i + 2 * n - 1].chars().rev().take_while(|c| !c.is_alphanumeric()).collect::<Vec<_>>().into_iter().rev().collect();
                    let last = &mut words[i + n - 1];
                    let keep_len = last.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
                    last.truncate(keep_len);
                    last.push_str(&tail);
                    words.drain(i + n..i + 2 * n);
                    changed = true;
                    break 'scan;
                }
                i += 1;
            }
        }
    }
    words.join(" ")
}

/// Sounds of hesitation. "um" is a word in Portuguese, so each language has its own.
const HESITATION_EN: &[&str] = &["um", "umm", "uh", "uhh", "uhm", "erm", "hmm"];
const HESITATION_PT: &[&str] = &["hum", "humm", "hmm", "uh", "uhm", "ãh", "ahn"];
/// Real words that are filler only when fenced by commas: "to be, like, bigger".
const FENCED_EN: &[&[&str]] = &[&["you", "know"], &["like"]];
const FENCED_PT: &[&[&str]] = &[&["tipo"], &["sabes"], &["pronto"], &["ah"]];
/// Words that open a clause: the comma before the filler stays for them.
const OPENS_CLAUSE: &[&str] = &[
    "i", "i'm", "it", "it's", "you", "we", "they", "he", "she", "if", "but", "because", "when", "so", "there's", "that's",
    "you're", "we're", "they're", "he's", "she's", "i've", "i'll", "please", "don't", "come",
    "eu", "ele", "ela", "nós", "eles", "elas", "se", "mas", "porque", "quando", "então",
];
/// After these the comma was only there for the filler.
const LEADS_ON: &[&str] = &["and", "but", "or", "because", "that", "if", "when", "e", "mas", "ou", "porque", "que", "se", "quando"];

/// A sentence worded as a question: "Can you...", "So is it...", "Será que...".
fn worded_as_question(words: &[String], pt: bool) -> bool {
    let lead: &[&str] = if pt { &["e", "mas", "então", "ok", "olha", "agora"] } else { &["so", "and", "but", "or", "ok", "okay", "yeah", "also", "now", "well", "then", "wait"] };
    let skip = words.iter().take_while(|w| lead.contains(&w.as_str())).count();
    let w: Vec<&str> = words[skip..].iter().map(String::as_str).collect();
    let at = |i: usize| w.get(i).copied().unwrap_or("");
    if pt {
        return matches!((at(0), at(1), at(2)), ("será", "que", _) | ("o", "que", "é") | ("como" | "onde" | "porque" | "quando" | "quem", "é", "que"));
    }
    const WHO: &[&str] = &["you", "i", "we", "they", "he", "she", "it", "this", "that", "there", "these", "those"];
    // Not "do", "have" or "should": "Do it", "Have it be", "Should it fail, ...".
    const ASK: &[&str] = &["can", "could", "would", "will", "does", "did", "is", "are", "am", "was", "were", "isn't", "aren't", "don't", "doesn't", "didn't", "can't", "won't"];
    let (ask, who) = if matches!(at(0), "what" | "why" | "how" | "where" | "when" | "who") { (at(1), at(2)) } else { (at(0), at(1)) };
    // "Don't you dare" aside, "don't" only asks with "you" or "we" and the like.
    ASK.contains(&ask) && WHO.contains(&who) && !(ask == "don't" && matches!(who, "it" | "this" | "that" | "there" | "these" | "those"))
        // "When I'm", "what it is": a statement's own order never gets here.
        && at(0) != "when"
}

/// Gives questions the "?" Whisper left as a full stop: sentences worded as a
/// question, and the last one when the voice went up at the end (`asked`).
/// Only ever swaps a "." for a "?".
pub fn mark_questions(s: &str, lang: &str, asked: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut start = 0;
    let bytes = s.as_bytes();
    for (i, _) in s.match_indices('.') {
        let last = i + 1 == s.len();
        // The end of a sentence: not "v1.8", "file.rs" or "...".
        if !(last || bytes[i + 1].is_ascii_whitespace()) || (i > 0 && bytes[i - 1] == b'.') {
            continue;
        }
        let from = s[start..i].rfind(['?', '!', '\n']).map_or(start, |k| start + k + 1);
        let words: Vec<String> = s[from..i].split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect();
        // By tone alone only a short one: long statements often end on a high
        // note too, and "I..." is telling, not asking.
        let by_tone = asked && last && words.len() <= 14 && !words.first().is_some_and(|w| matches!(w.as_str(), "i" | "i'm" | "i'll" | "i've" | "eu"));
        out.push_str(&s[start..i]);
        out.push(if by_tone || worded_as_question(&words, lang == "pt") { '?' } else { '.' });
        start = i + 1;
    }
    out.push_str(&s[start..]);
    out
}

/// Leaves out filler: "I want it to be, like, um, bigger" -> "I want it to be
/// bigger". Only ever removes words, never changes or adds one, and when a word
/// could be meant ("I like it", "que tipo de letra") it stays.
pub fn drop_fillers(s: &str, lang: &str) -> String {
    let pt = lang == "pt";
    let (sounds, fenced) = if pt { (HESITATION_PT, FENCED_PT) } else { (HESITATION_EN, FENCED_EN) };
    let core = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // A plain word with only punctuation after it (not "um", (um) or UM).
    let plain = |w: &str| w.starts_with(char::is_alphanumeric) && !(w.chars().count() > 1 && w.chars().filter(|c| c.is_alphabetic()).all(char::is_uppercase));
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out: Vec<String> = Vec::with_capacity(words.len());
    let mut dropped = false;
    let mut i = 0;
    while i < words.len() {
        // A run of fillers: "like, um, you know,".
        let mut j = i;
        while j < words.len() {
            let w = core(words[j]);
            let next = words.get(j + 1).map(|w| core(w)).unwrap_or_default();
            if plain(words[j]) && sounds.contains(&w.as_str()) && !matches!(next.as_str(), "huh" | "oh") {
                j += 1;
                continue;
            }
            let open = if j > i { true } else { out.last().is_some_and(|p| p.ends_with(',')) };
            let hit = fenced.iter().find(|f| {
                words.len() >= j + f.len()
                    && f.iter().enumerate().all(|(k, x)| core(words[j + k]) == *x && plain(words[j + k]))
                    && words[j + f.len() - 1].ends_with(',')
                    // "look, like, and share": a list, not filler.
                    && !words.get(j + f.len()).is_some_and(|n| ["and", "or", "e", "ou"].contains(&core(n).as_str()))
            });
            match hit {
                Some(f) if open => j += f.len(),
                _ => break,
            }
        }
        if j == i {
            out.push(words[i].to_string());
            i += 1;
            continue;
        }
        dropped = true;
        let tail: String = words[j - 1].chars().skip_while(|c| c.is_alphanumeric()).collect();
        let next = words.get(j).map(|w| core(w)).unwrap_or_default();
        if let Some(prev) = out.last_mut() {
            if tail.contains(['.', '?', '!']) {
                let keep = prev.trim_end_matches(',').len();
                prev.truncate(keep);
                if !prev.ends_with(['.', '?', '!']) {
                    prev.push_str(&tail);
                }
            } else if prev.ends_with(',') && tail == "," {
                let comma = OPENS_CLAUSE.contains(&next.as_str()) && !LEADS_ON.contains(&core(prev).as_str());
                if !comma {
                    prev.pop();
                }
            }
        }
        let starts = out.last().is_none_or(|p| p.ends_with(['.', '?', '!']));
        let capital = words[i].starts_with(char::is_uppercase);
        i = j;
        // The next word starts the sentence now.
        if starts && capital && i < words.len() {
            let mut c = words[i].chars();
            let first: String = c.next().map(|f| f.to_uppercase().collect()).unwrap_or_default();
            // Unless it's filler itself, seen on the next turn.
            if !sounds.contains(&core(words[i]).as_str()) {
                out.push(format!("{first}{}", c.as_str()));
                i += 1;
            }
        }
    }
    // Nothing but "Hmm.": then it was meant.
    if !dropped || out.is_empty() {
        return s.to_string();
    }
    // "and, uh, and do it" is a stutter once the "uh" is gone.
    drop_stutters(&out.join(" "))
}

/// Whisper writes a pause as "...". In the middle of a sentence it goes (or
/// becomes a full stop before a capital); at the start it goes; at the end it
/// stays "..." so the next dictation can carry the sentence on (see carry.rs).
/// A spoken "dot dot dot" / "ponto ponto ponto" becomes "…", which is kept.
pub fn ellipses(s: &str) -> String {
    let mut t = s.to_string();
    for spoken in ["dot dot dot", "ponto ponto ponto"] {
        while let Some(i) = t.to_lowercase().find(spoken) {
            t.replace_range(i..i + spoken.len(), "\u{E000}");
        }
    }
    let t = t.replace('…', "...");
    let mut out = String::new();
    let mut rest = t.as_str();
    while let Some(i) = rest.find("...") {
        let run = rest[i..].chars().take_while(|&c| c == '.').count();
        let before = format!("{out}{}", &rest[..i]);
        let after = &rest[i + run..];
        let next = after.trim_start().chars().next();
        out = before.trim_end().to_string();
        match next {
            None => out.push_str("..."),
            _ if out.is_empty() => {}
            Some(c) if c.is_uppercase() && !out.ends_with(|c: char| ".!?,;:".contains(c)) => out.push('.'),
            _ => {}
        }
        if next.is_some() && !out.is_empty() {
            out.push(' ');
        }
        rest = after.trim_start();
    }
    out.push_str(rest);
    out.replace('\u{E000}', "…").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Phrases whisper invents from silence or noise that nobody dictates
/// (video outros, subtitle credits): always dropped.
const ALWAYS_INVENTED: &[&str] = &[
    "thanks for watching", "thank you for watching", "legendas pela comunidade amara.org",
    "subtitles by the amara.org community",
];

/// Short phrases whisper also invents from noise, but that people really say
/// ("Obrigado.", "Thank you."): dropped only when the audio backs that up.
const OFTEN_INVENTED: &[&str] = &[
    "thank you", "thank you very much", "thanks", "you", "bye", "obrigado", "obrigada", "muito obrigado",
    "tchau", "e aí", "até a próxima", "okay", "ok", "so",
];

fn normalise(s: &str) -> String {
    s.trim().trim_end_matches(['.', '!', '?']).to_lowercase()
}

/// What the audio looked like, to tell a real "Obrigado." from an invented one.
#[derive(Clone, Copy, Debug)]
pub struct Evidence {
    /// Loudest 30 ms window (RMS, 0..1).
    pub peak: f32,
    /// Seconds of audio above the speech level.
    pub voiced_secs: f32,
    /// Highest no-speech probability whisper gave a segment it kept.
    pub no_speech: f32,
}

/// Quiet: a peak under about -34 dBFS is background noise, not a voice at the mic.
const WEAK_PEAK: f32 = 0.02;
/// Short: even "Bye." takes longer than this.
const SHORT_VOICED_SECS: f32 = 0.2;
/// Whisper itself doubts there was speech.
const DOUBTFUL_NO_SPEECH: f32 = 0.4;

/// True when `s` should be thrown away as invented: always for the stock
/// outro phrases, and for the short ones only when the audio was weak or short,
/// or whisper thought it was probably not speech.
pub fn drop_as_hallucination(s: &str, ev: &Evidence) -> bool {
    let l = normalise(s);
    if l.is_empty() || ALWAYS_INVENTED.contains(&l.as_str()) {
        return true;
    }
    OFTEN_INVENTED.contains(&l.as_str())
        && (ev.peak < WEAK_PEAK || ev.voiced_secs < SHORT_VOICED_SECS || ev.no_speech > DOUBTFUL_NO_SPEECH)
}

/// Whisper sometimes "hears" a line of its own prompt in noise ("I just carry on.").
/// A short dictation that is just a piece of the prompt is dropped.
pub fn echoes_prompt(s: &str, prompts: &[&str], voiced_secs: f32) -> bool {
    let l = normalise(s);
    let l = l.trim_matches(|c: char| !c.is_alphanumeric());
    if l.split_whitespace().count() < 2 || voiced_secs >= 1.0 {
        return false;
    }
    prompts.iter().any(|p| p.to_lowercase().contains(l))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Dry run over real dictations: SUSSURRO_STUTTER_FILE=<one per line>.
    #[test]
    fn questions_get_their_mark() {
        let en = |s: &str| mark_questions(s, "en", false);
        for (a, b) in [
            ("So can you do something like that.", "So can you do something like that?"),
            ("Is it possible. Then do it.", "Is it possible? Then do it."),
            ("Why is it slow. Fix it.", "Why is it slow? Fix it."),
            ("Great! Are you done.", "Great! Are you done?"),
        ] {
            assert_eq!(en(a), b);
        }
        for same in ["Do it.", "And do it on the GitHub as well.", "Have it be like that.", "What it is doing is fine.", "Don't do that.", "When I'm done, tell me.", "Version 1.8 is out.", "Can you wait...", "I can do it.", "Can you?", ""] {
            assert_eq!(en(same), same);
        }
        assert_eq!(mark_questions("Será que funciona.", "pt", false), "Será que funciona?");
        assert_eq!(mark_questions("Podes enviar.", "pt", false), "Podes enviar.");
    }

    #[test]
    fn a_rising_voice_marks_only_the_last_sentence() {
        assert_eq!(mark_questions("It works. My build uses AI.", "en", true), "It works. My build uses AI?");
        assert_eq!(mark_questions("O jogo já está pronto.", "pt", true), "O jogo já está pronto?");
        for same in ["I don't know.", "Eu vou já.", "Wow!", "Well, the map is done and the trees are gone and the water looks strange to me now."] {
            assert_eq!(mark_questions(same, "en", true), same);
        }
    }

    #[test]
    #[ignore]
    fn stutters_dry_run() {
        let Ok(p) = std::env::var("SUSSURRO_STUTTER_FILE") else { return };
        for l in std::fs::read_to_string(p).unwrap().lines() {
            let out = drop_stutters(l);
            if out != l {
                println!("- {l}\n+ {out}");
            }
        }
    }

    #[test]
    fn pt() {
        assert_eq!(to_pt_pt("Estou fazendo o registro de fato."), "Estou a fazer o registo de facto.");
        assert_eq!(to_pt_pt("O usuário perdeu o celular no ônibus"), "O utilizador perdeu o telemóvel no autocarro");
        assert_eq!(tidy("  [BLANK_AUDIO]  olá   mundo "), "olá mundo");
    }

    /// Dry run over real dictations: SUSSURRO_FILLER_FILE=<lang TAB text per line>.
    #[test]
    #[ignore]
    fn fillers_dry_run() {
        let Ok(p) = std::env::var("SUSSURRO_FILLER_FILE") else { return };
        for l in std::fs::read_to_string(p).unwrap().lines() {
            let Some((lang, text)) = l.split_once('\t') else { continue };
            let out = drop_fillers(text, lang);
            if out != text {
                println!("- {text}\n+ {out}");
            }
        }
    }

    #[test]
    fn fillers_go_in_english() {
        for (said, want) in [
            ("Um, can you check the logs?", "Can you check the logs?"),
            ("I want the button to be, like, a bit bigger.", "I want the button to be a bit bigger."),
            ("Go ahead and, uh, and do the thing.", "Go ahead and do the thing."),
            ("I was, you know, wondering.", "I was wondering."),
            ("It's, like, um, you know, hard.", "It's hard."),
            ("Um, uh, yes.", "Yes."),
            ("It broke, um.", "It broke."),
            ("Done. Uh, next one.", "Done. Next one."),
            ("It crashed, you know, it just stops.", "It crashed, it just stops."),
            ("But, like, I said so.", "But I said so."),
            ("It's not matching, like, you're being unfair.", "It's not matching, you're being unfair."),
        ] {
            assert_eq!(drop_fillers(said, "en"), want);
        }
    }

    #[test]
    fn fillers_go_in_portuguese() {
        for (said, want) in [
            ("Hum, podes ver isto?", "Podes ver isto?"),
            ("Eu queria, tipo, mudar a cor.", "Eu queria mudar a cor."),
            ("Eu acho que, pronto, devíamos ir.", "Eu acho que devíamos ir."),
            ("Vamos, hum, vamos marcar para sexta.", "Vamos marcar para sexta."),
            ("Quero um, hum, um bilhete.", "Quero um bilhete."),
        ] {
            assert_eq!(drop_fillers(said, "pt"), want);
        }
    }

    #[test]
    fn meant_words_are_not_fillers() {
        for (lang, s) in [
            ("en", "I like the way it looks."),
            ("en", "Do you know what I mean?"),
            ("en", "Look, like, and share."),
            ("en", "It looks like, you know what, never mind."),
            ("en", "Hmm."),
            ("en", "Uh huh, sure."),
            ("en", "The word \"um\" stays."),
            ("en", "It was very, very good."),
            ("en", "The UM campus."),
            ("pt", "Escreve-me um poema sobre o mar."),
            ("pt", "Quero um, não dois."),
            ("pt", "Que tipo de letra é este?"),
            ("pt", "O jantar já está pronto."),
            ("pt", "Pronto, já acabei."),
            ("pt", "Sabes a que horas chega o autocarro?"),
            ("pt", "Ah, que bom!"),
        ] {
            assert_eq!(drop_fillers(s, lang), s);
        }
    }

    #[test]
    fn pauses_are_not_ellipses() {
        assert_eq!(ellipses("so... we should go"), "so we should go");
        assert_eq!(ellipses("I was going to… I mean, yes."), "I was going to. I mean, yes.");
        assert_eq!(ellipses("...and then it broke"), "and then it broke");
        assert_eq!(ellipses("vamos ver se..."), "vamos ver se...");
        assert_eq!(ellipses("well,... ok"), "well, ok");
        assert_eq!(ellipses("wait dot dot dot what"), "wait … what");
        assert_eq!(ellipses("Nothing to change."), "Nothing to change.");
        assert_eq!(ellipses("v1.4.2 is out"), "v1.4.2 is out");
    }

    #[test]
    fn hallucinations_need_weak_audio() {
        let clear = Evidence { peak: 0.2, voiced_secs: 0.6, no_speech: 0.05 };
        // Really said, clearly: kept.
        assert!(!drop_as_hallucination("Obrigado.", &clear));
        assert!(!drop_as_hallucination("Thank you.", &clear));
        // Same words from a quiet room, a blip, or audio whisper doubts: dropped.
        assert!(drop_as_hallucination("Obrigado.", &Evidence { peak: 0.01, ..clear }));
        assert!(drop_as_hallucination("Thank you.", &Evidence { voiced_secs: 0.1, ..clear }));
        assert!(drop_as_hallucination("you", &Evidence { no_speech: 0.6, ..clear }));
        // Video outros and subtitle credits are never dictation.
        assert!(drop_as_hallucination("Thanks for watching!", &clear));
        // Stutters from real dictations.
        assert_eq!(drop_stutters("I think it it works."), "I think it works.");
        assert_eq!(drop_stutters("If I click it, it does nothing."), "If I click it, it does nothing.");
        assert_eq!(drop_stutters("I, I believe so"), "I believe so");
        assert_eq!(drop_stutters("wait for for the build"), "wait for the build");
        assert_eq!(drop_stutters("When you, when you go there"), "When you go there");
        assert_eq!(drop_stutters("so is it, is it working?"), "so is it working?");
        assert_eq!(drop_stutters("just like, just like Wispr"), "just like Wispr");
        assert_eq!(drop_stutters("use craft, craft anything"), "use craft anything");
        assert_eq!(drop_stutters("I, I."), "I.");
        // Meant twice, or not a stutter.
        assert_eq!(drop_stutters("No, no, that's fine."), "No, no, that's fine.");
        assert_eq!(drop_stutters("Ok, ok, go."), "Ok, ok, go.");
        assert_eq!(drop_stutters("I know that that works."), "I know that that works.");
        assert_eq!(drop_stutters("Done. Done."), "Done. Done.");
        assert_eq!(drop_stutters("Room 10 10 times"), "Room 10 10 times");
        assert_eq!(drop_stutters("muito muito bom"), "muito muito bom");
        assert_eq!(drop_stutters("Olá, olá, tudo bem?"), "Olá, tudo bem?");
        assert!(echoes_prompt("I just carry on.", &["and when I pause, I just carry on."], 0.1));
        assert!(!echoes_prompt("I just carry on.", &["and when I pause, I just carry on."], 1.5));
        assert!(!echoes_prompt("Hello.", &["Hello, how are you?"], 0.1));
        assert!(drop_as_hallucination("  ", &clear));
        // Ordinary text is never touched.
        assert!(!drop_as_hallucination("Obrigado pela ajuda.", &Evidence { peak: 0.01, voiced_secs: 0.0, no_speech: 0.7 }));
    }
}
