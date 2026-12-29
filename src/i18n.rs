//! The window's language: English or European Portuguese.
//!
//! Strings are looked up by their English text: `t("Saved")` gives "Saved" or
//! "Guardado". Strings with values use `{name}` placeholders through `tf!`:
//! `tf!("Version {v}", v = ver)`. Plurals pick one of two keys by the number
//! (both languages use the singular only for exactly 1).
//!
//! The language is one atomic, set from the settings by the window (and by the
//! tray menu when it opens). The engine's own messages, error texts from
//! Windows and the changelog stay in English.

use crate::config::UiLang;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Pt,
}

static LANG: AtomicU8 = AtomicU8::new(0);

pub fn set(l: Lang) {
    LANG.store(if l == Lang::Pt { 1 } else { 0 }, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 { Lang::Pt } else { Lang::En }
}

/// Windows shows its own UI in Portuguese (primary language 0x16, any region).
pub fn windows_is_portuguese() -> bool {
    static PT: OnceLock<bool> = OnceLock::new();
    *PT.get_or_init(|| {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetUserDefaultUILanguage() -> u16;
        }
        (unsafe { GetUserDefaultUILanguage() } & 0x3FF) == 0x16
    })
}

/// The language to show for a setting. SUSSURRO_UI_LANG=en|pt overrides it
/// (screenshots), like SUSSURRO_THEME does for the theme.
pub fn resolve(setting: UiLang) -> Lang {
    match std::env::var("SUSSURRO_UI_LANG").as_deref() {
        Ok("pt") => return Lang::Pt,
        Ok("en") => return Lang::En,
        _ => {}
    }
    match setting {
        UiLang::English => Lang::En,
        UiLang::Portuguese => Lang::Pt,
        UiLang::System if windows_is_portuguese() => Lang::Pt,
        UiLang::System => Lang::En,
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| PT.iter().copied().collect())
}

/// `en` in the current language.
pub fn t(en: &'static str) -> &'static str {
    tr(lang(), en)
}

/// `en` in language `l` (English, or the Portuguese when there is one).
pub fn tr(l: Lang, en: &'static str) -> &'static str {
    match l {
        Lang::En => en,
        Lang::Pt => table().get(en).copied().unwrap_or(en),
    }
}

/// A string that isn't a literal (one the engine sends, like "Retry download").
pub fn t_dyn(en: &str) -> String {
    match lang() {
        Lang::En => en.to_string(),
        Lang::Pt => table().get(en).map_or_else(|| en.to_string(), |s| s.to_string()),
    }
}

/// Puts the values into the `{name}` placeholders.
pub fn fill(text: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = text.to_string();
    for (name, v) in args {
        out = out.replace(&format!("{{{name}}}"), &v.to_string());
    }
    out
}

/// `tf!("Version {v}", v = ver)`: the translated text with its values filled in.
#[macro_export]
macro_rules! tf {
    ($key:literal $(, $name:ident = $val:expr)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::t($key), &[$((stringify!($name), &$val as &dyn std::fmt::Display)),*])
    };
}

/// For the few words that mean two things in English ("Light" theme, "Light"
/// use): the Portuguese given right where it's used.
pub fn pick(en: &'static str, pt: &'static str) -> &'static str {
    if lang() == Lang::Pt { pt } else { en }
}

/// 1,234,567 in English; 1 234 567 (no-break spaces) in Portuguese.
pub fn thousands(n: u64) -> String {
    let sep = if lang() == Lang::Pt { '\u{A0}' } else { ',' };
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(sep);
        }
        out.push(c);
    }
    out
}

/// A number with `places` decimals: "2.5" or "2,5".
pub fn decimal(x: f64, places: usize) -> String {
    let s = format!("{x:.places$}");
    if lang() == Lang::Pt { s.replace('.', ",") } else { s }
}

const MONTHS_EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MONTHS_PT: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
const MONTHS_PT_LONG: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const DAYS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DAYS_PT: [&str; 7] = ["Domingo", "Segunda-feira", "Terça-feira", "Quarta-feira", "Quinta-feira", "Sexta-feira", "Sábado"];
const DAYS_EN_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const DAYS_PT_SHORT: [&str; 7] = ["Dom.", "Seg.", "Ter.", "Qua.", "Qui.", "Sex.", "Sáb."];

/// Short month name, `m` 1..=12: "Dec" or "dez".
pub fn month_short(m: usize) -> &'static str {
    let i = m.clamp(1, 12) - 1;
    if lang() == Lang::Pt { MONTHS_PT[i] } else { MONTHS_EN[i] }
}

/// A day heading (`weekday` 0 = Sunday): "Monday 3 Mar" or "Segunda-feira, 3 de março".
pub fn date_long(weekday: usize, day: u32, month: usize) -> String {
    let (w, m) = (weekday % 7, month.clamp(1, 12) - 1);
    match lang() {
        Lang::En => format!("{} {} {}", DAYS_EN[w], day, MONTHS_EN[m]),
        Lang::Pt => format!("{}, {} de {}", DAYS_PT[w], day, MONTHS_PT_LONG[m]),
    }
}

/// A short date: "Wed 9 Dec" / "Qua., 9 dez.", with the year when given.
pub fn date_short(weekday: usize, day: u32, month: usize, year: Option<i64>) -> String {
    let (w, m) = (weekday % 7, month.clamp(1, 12) - 1);
    let s = match lang() {
        Lang::En => format!("{} {} {}", DAYS_EN_SHORT[w], day, MONTHS_EN[m]),
        Lang::Pt => format!("{} {} {}.", DAYS_PT_SHORT[w], day, MONTHS_PT[m]),
    };
    match year {
        Some(y) => format!("{s} {y}"),
        None => s,
    }
}

/// English text → European Portuguese. Keys are exactly the English strings
/// used in ui.rs, insights_page.rs, insights.rs and traymenu.rs.
const PT: &[(&str, &str)] = &[
    // Sidebar and pages
    ("Home", "Início"),
    ("Insights", "Estatísticas"),
    ("History", "Histórico"),
    ("Dictionary", "Dicionário"),
    ("Snippets", "Textos rápidos"),
    ("Settings", "Definições"),
    ("Version {v}", "Versão {v}"),
    ("The engine isn't running. Open Sussurro from the Start menu.", "O motor não está a correr. Abra o Sussurro no menu Iniciar."),
    // Window buttons
    ("Minimise", "Minimizar"),
    ("Restore", "Restaurar"),
    ("Maximise", "Maximizar"),
    ("Close", "Fechar"),
    // Times
    ("under a minute", "menos de um minuto"),
    ("1 minute", "1 minuto"),
    ("{n} minutes", "{n} minutos"),
    ("{n} hours", "{n} horas"),
    // Keys
    ("Left Ctrl", "Ctrl esq."),
    ("Right Ctrl", "Ctrl dir."),
    ("Left Shift", "Shift esq."),
    ("Right Shift", "Shift dir."),
    ("Left Alt", "Alt esq."),
    ("Right Alt", "Alt dir."),
    ("Right Win", "Win dir."),
    ("Space", "Espaço"),
    ("Page Up", "Page Up"),
    ("Page Down", "Page Down"),
    ("Left", "Esquerda"),
    ("Right", "Direita"),
    ("Up", "Cima"),
    ("Down", "Baixo"),
    ("Menu", "Menu"),
    // Notices
    ("Learned: {words}", "Aprendido: {words}"),
    ("Word removed", "Palavra removida"),
    ("Words removed", "Palavras removidas"),
    ("Saved", "Guardado"),
    ("Copied", "Copiado"),
    ("Deleted", "Apagado"),
    ("Undone", "Anulado"),
    ("Undo", "Anular"),
    ("Dismiss", "Fechar"),
    ("Fix all", "Corrigir todos"),
    ("Added {word} to your Dictionary", "{word} adicionado ao Dicionário"),
    ("Fixed", "Corrigido"),
    ("Fixed 1 more dictation", "Corrigido em mais 1 ditado"),
    ("Fixed {n} more dictations", "Corrigido em mais {n} ditados"),
    (". Also in 1 other dictation", ". Também em mais 1 ditado"),
    (". Also in {n} other dictations", ". Também em mais {n} ditados"),
    ("Couldn't fix it: that dictation changed meanwhile. Try again.", "Não foi possível corrigir: o ditado mudou entretanto. Tente de novo."),
    ("Hold {keys} anywhere, talk, and let go.", "Mantenha premido {keys} em qualquer lado, fale e solte."),
    // Updates
    ("Sussurro {v} is available", "O Sussurro {v} está disponível"),
    ("You have the latest version", "Esta é a versão mais recente"),
    ("Couldn't check: {e}", "Não foi possível verificar: {e}"),
    ("Try again", "Tentar de novo"),
    ("Release notes", "Notas da versão"),
    ("Update now", "Atualizar agora"),
    ("Later", "Mais tarde"),
    ("Sussurro {v} didn't install", "O Sussurro {v} não foi instalado"),
    ("Sussurro {v} is ready to install", "O Sussurro {v} está pronto a instalar"),
    ("Downloading the new version… {pct}%", "A transferir a nova versão… {pct}%"),
    ("You have {v}. It takes a few seconds and keeps your settings.", "Versão atual: {v}. Demora uns segundos e mantém as definições."),
    ("Skip this version", "Ignorar esta versão"),
    ("Checking…", "A verificar…"),
    ("Updating…", "A atualizar…"),
    // Dictionary tag
    ("Learned", "Aprendida"),
    ("Added by Sussurro after you corrected it", "Adicionada pelo Sussurro depois de uma correção"),
    // Home
    ("words today", "palavras hoje"),
    ("this week", "esta semana"),
    ("words a minute", "palavras por minuto"),
    ("1 word in total.", "1 palavra no total."),
    ("{n} words in total.", "{n} palavras no total."),
    (" Compared with typing at {wpm} words a minute, that's {time} saved.", " Face a escrever ao teclado a {wpm} palavras por minuto, poupou {time}."),
    ("Recent", "Recentes"),
    ("What you dictate will show up here. Click a line to copy it.", "O que ditar aparece aqui. Clique numa linha para a copiar."),
    ("Sussurro can't dictate right now", "O Sussurro não consegue ditar agora"),
    // Voice card
    ("Sussurro is off", "O Sussurro está desligado"),
    ("Open Sussurro from the Start menu to dictate.", "Abra o Sussurro no menu Iniciar para ditar."),
    ("Listening", "A ouvir"),
    ("Let go of", "Solte"),
    ("when you're done", "quando terminar"),
    ("Writing it down", "A escrever"),
    ("It goes where your cursor is.", "O texto vai para onde está o cursor."),
    ("Something went wrong", "Algo correu mal"),
    ("Sussurro couldn't start. Restart it from the Start menu.", "O Sussurro não arrancou. Reinicie-o no menu Iniciar."),
    ("Getting ready", "A preparar"),
    ("The speech model is loading. It takes a moment the first time.", "O modelo de voz está a carregar. Da primeira vez demora um pouco."),
    ("Ready when you are", "Pronto quando quiser"),
    ("Hold", "Mantenha premido"),
    ("talk, let go", "fale e solte"),
    // History
    ("Delete", "Apagar"),
    ("Copy", "Copiar"),
    ("Sussurro will spell it this way from now on.", "O Sussurro passa a escrever assim."),
    ("Fixes this dictation only: it's an everyday word.", "Corrige só este ditado: é uma palavra comum."),
    ("Fix", "Corrigir"),
    ("Tip: click any word to fix how it's spelled.", "Dica: clique numa palavra para corrigir a ortografia."),
    ("Got it", "Entendido"),
    ("History is switched off in Settings, so new dictations aren't saved.", "O histórico está desligado nas Definições, por isso os novos ditados não são guardados."),
    ("Everything you dictate is kept here, on this PC only.", "Tudo o que ditar fica aqui, só neste PC."),
    ("1 dictation, kept on this PC only.", "1 ditado, guardado só neste PC."),
    ("{n} dictations, kept on this PC only.", "{n} ditados, guardados só neste PC."),
    ("Hold the keys anywhere and talk. Everything you dictate shows up here, on this PC only.", "Mantenha as teclas premidas em qualquer lado e fale. Tudo o que ditar aparece aqui, só neste PC."),
    ("Hold the key anywhere and talk. Everything you dictate shows up here, on this PC only.", "Mantenha a tecla premida em qualquer lado e fale. Tudo o que ditar aparece aqui, só neste PC."),
    ("Nothing said yet", "Ainda não disse nada"),
    ("Try it now", "Experimentar agora"),
    ("Search what you said", "Procurar no que disse"),
    ("Cancel", "Cancelar"),
    ("Yes, delete everything", "Sim, apagar tudo"),
    ("History cleared", "Histórico apagado"),
    ("Clear history", "Apagar histórico"),
    ("Nothing you said matches “{q}”.", "Nada do que disse corresponde a «{q}»."),
    ("Showing the newest {shown} of {total}.", "A mostrar os {shown} mais recentes de {total}."),
    ("Show more", "Mostrar mais"),
    ("Today", "Hoje"),
    ("Yesterday", "Ontem"),
    // Dictionary
    ("Names, slang and rare words, spelled the way you want them. Sussurro gives these to the speech model and fixes them after.", "Nomes, calão e palavras raras, escritos como quiser. O Sussurro passa-os ao modelo de voz e corrige-os depois."),
    ("Add word", "Adicionar"),
    ("Word or phrase, e.g. Kubernetes", "Palavra, p. ex. Kubernetes"),
    ("Write instead (optional)", "Substituir por (opcional)"),
    ("Word added", "Palavra adicionada"),
    ("Teach it a word", "Ensine-lhe uma palavra"),
    ("Names, brands or slang it gets wrong. Add the word once and it is spelled right from then on.", "Nomes, marcas ou calão que saem mal. Adicione a palavra uma vez e passa a sair bem."),
    ("Add a word", "Adicionar uma palavra"),
    ("Remove", "Remover"),
    // Snippets
    ("Say a short phrase and Sussurro types the full text: an address, a sign-off, a link.", "Diga uma frase curta e o Sussurro escreve o texto todo: uma morada, uma despedida, um link."),
    ("Add snippet", "Adicionar"),
    ("When I say…  e.g. o meu email", "Ao dizer…  p. ex. o meu email"),
    ("…type this", "…escrever isto"),
    ("Snippet added", "Texto rápido adicionado"),
    ("sign off", "despedida"),
    ("Best regards,", "Cumprimentos,"),
    ("Say less, type more", "Diga pouco, escreva muito"),
    ("Pick a short phrase to say and the text it should type: an address, a sign-off, a link.", "Escolha uma frase curta para dizer e o texto que deve sair: uma morada, uma despedida, um link."),
    ("Add a snippet", "Adicionar um texto rápido"),
    ("Snippet removed", "Texto rápido removido"),
    // Settings
    ("Changes apply straight away.", "As alterações aplicam-se logo."),
    ("Microphone not found, using Windows default.", "Microfone não encontrado, a usar o predefinido do Windows."),
    ("Talk to check the level.", "Fale para ver o nível."),
    ("running on your graphics card", "a correr na placa gráfica"),
    ("running on your processor", "a correr no processador"),
    ("starting", "a arrancar"),
    ("not running", "parado"),
    ("downloading the speech model", "a transferir o modelo de voz"),
    ("loading the speech model", "a carregar o modelo de voz"),
    ("stopped by an error (see Home)", "parado por um erro (ver Início)"),
    ("Dictation", "Ditado"),
    ("General", "Geral"),
    ("Text", "Texto"),
    ("Sound and pill", "Som e pílula"),
    ("App", "App"),
    ("Advanced", "Avançado"),
    ("Talking", "Falar"),
    ("Hold it, talk, let go.", "Mantenha premida, fale e solte."),
    ("Double-tap the talk key to keep recording. Tap again to stop.", "Prima duas vezes a tecla para continuar a gravar. Prima outra vez para parar."),
    ("Your voice", "A sua voz"),
    ("The language you speak.", "A língua em que fala."),
    ("Fits the text to where your cursor is.", "Ajusta o texto ao sítio do cursor."),
    ("Adds a space when needed, starts lowercase mid-sentence, and skips the full stop if the sentence carries on.", "Põe um espaço quando falta, começa em minúscula a meio da frase e não põe ponto final se a frase continuar."),
    ("Drops um, uh and hum.", "Tira hum, uh e um (em inglês)."),
    ("Also like, you know and tipo when they're only filler. Your other words stay as you said them.", "Tira também tipo, sabes, like e you know quando são só enchimento. As outras palavras ficam como as disse."),
    ("Remembers the words you fix after a dictation.", "Memoriza as palavras que corrige depois de um ditado."),
    ("Paused while Keep history is off.", "Em pausa enquanto Guardar histórico estiver desligado."),
    ("Sound", "Som"),
    ("Start and stop sounds", "Sons de início e fim"),
    ("A soft tap when listening starts and stops.", "Um toque suave quando começa e deixa de ouvir."),
    ("Other apps go quiet, then come back when you stop.", "As outras apps ficam em silêncio e voltam quando termina."),
    ("Pill", "Pílula"),
    ("Shows the small round logo when you're not talking.", "Mostra o pequeno logótipo redondo quando não está a falar."),
    ("Startup and look", "Arranque e aspeto"),
    ("Runs quietly in the tray.", "Fica discretamente na área de notificação."),
    ("System follows Windows.", "Sistema segue o Windows."),
    ("This window and the pill's menu.", "Esta janela e o menu da pílula."),
    ("Your data", "Os seus dados"),
    ("Saves what you dictate, only on this PC.", "Guarda o que dita, só neste PC."),
    ("Checks for new versions while it runs. Nothing is installed until you say so.", "Procura novas versões enquanto corre. Nada é instalado sem autorização."),
    ("Try Typing if an app blocks pasting.", "Experimente Escrever se uma app não deixar colar."),
    ("Now {now}.", "Agora {now}."),
    ("The processor works on any PC but is slower.", "O processador funciona em qualquer PC, mas é mais lento."),
    ("Long dictations are ready the moment you let go.", "Os ditados longos ficam prontos assim que solta a tecla."),
    ("Unloads the speech model after 10 minutes.", "Tira o modelo de voz da memória após 10 minutos."),
    ("Style", "Estilo"),
    ("For chats with friends", "Para conversas com amigos"),
    ("For work chat", "Para o chat de trabalho"),
    ("For your email", "Para o seu email"),
    ("For everything else", "Para tudo o resto"),
    ("How your words look in each kind of app.", "Como fica o texto em cada tipo de app."),
    ("Capitals and punctuation", "Maiúsculas e pontuação"),
    ("Capitals, less punctuation", "Maiúsculas, menos pontuação"),
    ("No capitals, less punctuation", "Sem maiúsculas, menos pontuação"),
    ("Talk key", "Tecla para falar"),
    ("Hold it, talk, let go. Caps Lock stops working as Caps Lock.", "Mantenha premida, fale e solte. O Caps Lock deixa de funcionar como Caps Lock."),
    ("Left Ctrl + Win", "Ctrl esq. + Win"),
    ("Custom", "Personalizada"),
    ("Use up to four keys.", "Use até quatro teclas."),
    ("Hold the keys you want, then let go. Esc cancels.", "Mantenha premidas as teclas que quer e solte. Esc cancela."),
    ("Hold it, talk, let go. Click your keys to pick others.", "Mantenha premida, fale e solte. Clique nas suas teclas para escolher outras."),
    ("Press your keys…", "Prima as suas teclas…"),
    ("Escape cancels a dictation, so it can't be part of the talk key.", "O Esc cancela um ditado, por isso não pode fazer parte da tecla para falar."),
    ("Add Ctrl, Alt or Win to that key, or pick an F-key, so you can still type it.", "Junte Ctrl, Alt ou Win a essa tecla, ou escolha uma tecla F, para ainda a conseguir escrever."),
    ("Microphone", "Microfone"),
    ("Windows default", "Predefinido do Windows"),
    ("Dictation language", "Idioma do ditado"),
    ("Auto picks English or Portuguese each time. Portuguese is always written the European way.", "Auto escolhe inglês ou português em cada ditado. O português é sempre o de Portugal."),
    ("Auto", "Auto"),
    ("English", "Inglês"),
    ("Insert text by", "Inserir texto"),
    ("Pasting is instant and puts your clipboard back. Typing works in apps that block pasting.", "Colar é instantâneo e repõe a área de transferência. Escrever funciona nas apps que não deixam colar."),
    ("Pasting", "Colar"),
    ("Typing", "Escrever"),
    ("Learn from my corrections", "Aprender com as correções"),
    ("After a dictation, Sussurro reads back the text box for a few seconds to spot words you fix. Nothing leaves this PC.", "Depois de um ditado, o Sussurro relê a caixa de texto durante uns segundos para ver que palavras corrige. Nada sai deste PC."),
    ("Hands-free", "Mãos livres"),
    ("Hear it", "Ouvir"),
    ("Mute other audio while I talk", "Silenciar outros sons enquanto falo"),
    ("Keep the pill on screen", "Manter a pílula no ecrã"),
    ("Smart spacing and capitals", "Espaços e maiúsculas inteligentes"),
    ("Leave out filler words", "Tirar palavras de enchimento"),
    ("Free memory when idle", "Libertar memória quando parado"),
    ("After 10 minutes without dictating, the speech model leaves memory. It loads again when you press the talk key, so the first dictation can take a second or two longer.", "Após 10 minutos sem ditar, o modelo de voz sai da memória. Volta a carregar quando prime a tecla para falar, por isso o primeiro ditado pode demorar mais um ou dois segundos."),
    ("Formal", "Formal"),
    ("Casual", "Informal"),
    ("Very casual", "Muito informal"),
    ("Chats", "Conversas"),
    ("Work chat", "Chat de trabalho"),
    ("Email", "Email"),
    ("Everything else", "Tudo o resto"),
    ("All other apps and sites.", "Todas as outras apps e sites."),
    ("Hey, are you free tomorrow? Let's do 12, if that works.", "Olá, estás livre amanhã? Podemos ir às 12, se der."),
    ("Hey are you free tomorrow? Let's do 12 if that works", "Olá estás livre amanhã? Podemos ir às 12 se der"),
    ("hey are you free tomorrow? let's do 12 if that works", "olá estás livre amanhã? podemos ir às 12 se der"),
    ("Speech engine", "Motor de voz"),
    ("Speech model", "Modelo de voz"),
    ("Whisper is the most accurate.", "O Whisper é o mais preciso."),
    ("TinyASR (experimental)", "TinyASR (experimental)"),
    ("TinyASR is experimental. It's a 38 MB download, very fast on any processor and leaves the graphics card free, but it gets more words wrong, mostly names and technical words.", "O TinyASR é experimental. É uma transferência de 38 MB, muito rápido em qualquer processador e deixa a placa gráfica livre, mas erra mais palavras, sobretudo nomes e termos técnicos."),
    ("Run on", "Executar em"),
    ("Graphics card", "Placa gráfica"),
    ("Processor only", "Só processador"),
    ("Write while I talk", "Escrever enquanto falo"),
    ("Weighs five possible sentences instead of one and keeps the best. Can help with names, noise and mumbling. Each dictation takes a bit longer.", "Compara cinco frases possíveis em vez de uma e fica com a melhor. Pode ajudar com nomes, ruído e fala pouco clara. Cada ditado demora um pouco mais."),
    ("Long dictations are written in pieces while you talk, so they're ready the moment you let go.", "Os ditados longos são escritos aos bocados enquanto fala e ficam prontos assim que solta a tecla."),
    ("Window", "Janela"),
    ("Appearance", "Aspeto"),
    ("System", "Sistema"),
    ("Light", "Claro"),
    ("Dark", "Escuro"),
    ("Window language", "Idioma da janela"),
    ("Keep history", "Guardar histórico"),
    ("Start with Windows", "Iniciar com o Windows"),
    ("Starts with Windows", "Inicia com o Windows"),
    ("Won't start with Windows", "Não inicia com o Windows"),
    ("Your files", "Ficheiros"),
    ("Settings, history, dictionary and the speech model.", "Definições, histórico, dicionário e o modelo de voz."),
    ("Open folder", "Abrir pasta"),
    ("About", "Sobre"),
    ("Updates", "Atualizações"),
    ("Check now", "Verificar agora"),
    ("What's new", "Novidades"),
    ("Source code", "Código-fonte"),
    ("Free and open source under the MIT license.", "Gratuito e de código aberto, com licença MIT."),
    ("Open on GitHub", "Abrir no GitHub"),
    // What's new
    ("← Settings", "← Definições"),
    ("What changed in each version of Sussurro.", "O que mudou em cada versão do Sussurro (as notas estão em inglês)."),
    ("Available", "Disponível"),
    ("Downloading… {pct}%", "A transferir… {pct}%"),
    ("The last try didn't install: {e}", "A última tentativa não instalou: {e}"),
    ("Installed", "Instalada"),
    ("Added", "Novo"),
    ("Changed", "Alterado"),
    ("Removed", "Removido"),
    // Welcome
    ("Talk anywhere.\nIt types for you.", "Fale em qualquer lado.\nO Sussurro escreve."),
    ("Hold two keys, say what you want to write, let go. Everything stays on this PC.", "Mantenha duas teclas premidas, diga o que quer escrever e solte. Tudo fica neste PC."),
    ("Hold one key, say what you want to write, let go. Everything stays on this PC.", "Mantenha uma tecla premida, diga o que quer escrever e solte. Tudo fica neste PC."),
    ("Which microphone?", "Que microfone?"),
    ("Say something: the bars move on the one that hears you.", "Diga alguma coisa: as barras mexem-se no microfone que o ouve."),
    ("Try it once", "Experimente uma vez"),
    ("and say anything.", "e diga qualquer coisa."),
    ("Your words will show up here.", "As palavras aparecem aqui."),
    ("It works. You are set up.", "Funciona. Está tudo pronto."),
    ("Sussurro isn't running. Open it from the Start menu, then try again.", "O Sussurro não está a correr. Abra-o no menu Iniciar e tente de novo."),
    ("History is off, so your words won't show here. They still go where your cursor is.", "O histórico está desligado, por isso as palavras não aparecem aqui. Continuam a ir para onde está o cursor."),
    ("Get started", "Começar"),
    ("Next", "Seguinte"),
    ("Done", "Concluir"),
    ("Skip", "Saltar"),
    ("Headset microphone", "Microfone dos auscultadores"),
    ("Webcam microphone", "Microfone da webcam"),
    ("Looking for microphones…", "À procura de microfones…"),
    // Insights
    ("30 days", "30 dias"),
    ("All time", "Sempre"),
    ("Time saved by talking", "Tempo poupado a falar"),
    ("words in total", "palavras no total"),
    ("fixes made", "correções"),
    ("Nothing dictated in the last 30 days.", "Nada ditado nos últimos 30 dias."),
    ("Typing the same {n} word at 40 a minute would have taken {time}.", "Escrever {n} palavra ao teclado, a 40 por minuto, levaria {time}."),
    ("Typing the same {n} words at 40 a minute would have taken {time}.", "Escrever as mesmas {n} palavras ao teclado, a 40 por minuto, levaria {time}."),
    ("Start a streak today", "Comece hoje uma sequência"),
    ("1 day so far", "1 dia até agora"),
    ("{n} days in a row", "{n} dias seguidos"),
    ("Longest {n}", "Recorde: {n}"),
    ("More", "Mais"),
    ("Less", "Menos"),
    ("M", "S"),
    ("W", "Q"),
    ("F", "S"),
    ("Words", "Palavras"),
    ("Apps", "Apps"),
    ("Most in", "Mais em"),
    ("Where you talk", "Onde fala"),
    ("Nothing in the last 30 days.", "Nada nos últimos 30 dias."),
    ("1 app in total", "1 app no total"),
    ("{n} apps in total", "{n} apps no total"),
    ("1 word", "1 palavra"),
    ("{n} words", "{n} palavras"),
    ("Time saved", "Tempo poupado"),
    ("This month", "Este mês"),
    ("Dictations", "Ditados"),
    ("Average", "Média"),
    ("{n} words each", "{n} palavras cada"),
    ("Speed", "Velocidade"),
    ("Last 30 days", "Últimos 30 dias"),
    ("words a minute · {x} typing", "palavras por minuto · {x} mais rápido"),
    ("Dictate on a few more days to see your speed over time.", "Dite em mais alguns dias para ver a evolução da velocidade."),
    ("Dashed line: your average", "Linha tracejada: média"),
    ("Dictate a few times and Sussurro works out your speed, time saved and streak. It all stays on this PC.", "Dite algumas vezes e o Sussurro calcula a velocidade, o tempo poupado e a sequência. Fica tudo neste PC."),
    ("Your numbers show up here", "Os números aparecem aqui"),
    ("Same as last month", "Igual ao mês passado"),
    ("↓ {n}% this month", "↓ {n}% este mês"),
    ("↑ {n}% this month", "↑ {n}% este mês"),
    ("↑ {n}× this month", "↑ {n}× este mês"),
    ("↑ 20×+ this month", "↑ 20×+ este mês"),
    ("Personal messages", "Mensagens pessoais"),
    ("Work messages", "Mensagens de trabalho"),
    ("Emails", "E-mails"),
    ("AI prompts", "Pedidos à IA"),
    ("Code & terminal", "Código e terminal"),
    ("Documents", "Documentos"),
    ("Other", "Outros"),
    ("Power", "Intensivo"),
    ("Moderate", "Moderado"),
    // Tray menu
    ("Ready", "Pronto"),
    ("Writing", "A escrever"),
    ("Loading", "A carregar"),
    ("Downloading {pct}%", "A transferir {pct}%"),
    ("Error", "Erro"),
    ("Open Sussurro", "Abrir o Sussurro"),
    ("Hide for 1 hour", "Esconder durante 1 hora"),
    ("Paste last transcript", "Colar o último ditado"),
    ("Transcript history", "Histórico de ditados"),
    ("Turn off the pill", "Desligar a pílula"),
    ("Quit", "Sair"),
    ("Nothing dictated yet", "Ainda não há ditados"),
    ("Retry download", "Tentar transferir de novo"),
    ("Retry loading the model", "Tentar carregar o modelo de novo"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashSet};

    fn placeholders(s: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            let after = &rest[i + 1..];
            match after.find('}') {
                Some(j) if after[..j].chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && j > 0 => {
                    out.insert(after[..j].to_string());
                    rest = &after[j + 1..];
                }
                _ => rest = after,
            }
        }
        out
    }

    #[test]
    fn every_key_has_both_languages() {
        let mut seen = HashSet::new();
        for (en, pt) in PT {
            assert!(!en.trim().is_empty(), "empty English key");
            assert!(!pt.trim().is_empty(), "no Portuguese for {en:?}");
            assert!(seen.insert(*en), "key twice: {en:?}");
            assert_eq!(placeholders(en), placeholders(pt), "placeholders differ for {en:?}");
        }
    }

    #[test]
    fn portuguese_is_european() {
        // Words that give away Brazilian Portuguese (or a "você" voice).
        let banned = ["você", "tela", "arquivo", "baixar", "salvar", "deletar", "usuário", "aplicativo", "contato", "registro", "celular", "equipe", "time "];
        for (en, pt) in PT {
            let low = format!(" {} ", pt.to_lowercase());
            for b in banned {
                let hit = low.match_indices(b).any(|(i, _)| {
                    let before = low[..i].chars().last().is_none_or(|c| !c.is_alphabetic());
                    let after = low[i + b.len()..].chars().next().is_none_or(|c| !c.is_alphabetic());
                    before && after
                });
                assert!(!hit, "{b:?} in the Portuguese for {en:?}: {pt}");
            }
        }
    }

    /// Unescapes the few escapes used inside keys (\n, \", \\).
    fn unescape(s: &str) -> String {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\\' {
                match it.next() {
                    Some('n') => out.push('\n'),
                    Some(o) => out.push(o),
                    None => {}
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    /// Every `t("…")` and `tf!("…")` in the window's sources, as written.
    fn keys_used(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["t(\"", "tf!(\""] {
            for (i, _) in src.match_indices(pat) {
                let prev = src[..i].chars().last();
                if prev.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let body = &src[i + pat.len()..];
                let mut end = None;
                let mut esc = false;
                for (j, c) in body.char_indices() {
                    if esc {
                        esc = false;
                    } else if c == '\\' {
                        esc = true;
                    } else if c == '"' {
                        end = Some(j);
                        break;
                    }
                }
                if let Some(j) = end {
                    out.push(unescape(&body[..j]));
                }
            }
        }
        out
    }

    #[test]
    fn every_string_in_the_window_is_translated() {
        let keys: HashSet<&str> = PT.iter().map(|(en, _)| *en).collect();
        let mut used = 0;
        for (name, src) in [
            ("ui.rs", include_str!("ui.rs")),
            ("insights_page.rs", include_str!("insights_page.rs")),
            ("insights.rs", include_str!("insights.rs")),
            ("traymenu.rs", include_str!("traymenu.rs")),
        ] {
            for k in keys_used(src) {
                used += 1;
                assert!(keys.contains(k.as_str()), "{name}: no Portuguese for {k:?}");
            }
        }
        assert!(used > 200, "only {used} strings found");
    }

    #[test]
    fn lookup_and_fill() {
        assert_eq!(tr(Lang::En, "Saved"), "Saved");
        assert_eq!(tr(Lang::Pt, "Saved"), "Guardado");
        assert_eq!(tr(Lang::Pt, "not a key"), "not a key");
        assert_eq!(fill(tr(Lang::Pt, "Version {v}"), &[("v", &"1.4.0")]), "Versão 1.4.0");
        assert_eq!(placeholders("A {n} b {pct}% {x"), ["n", "pct"].iter().map(|s| s.to_string()).collect());
    }
}
