//! Ready-made voices: which effects are on and how their knobs are set. Names, descriptions and categories
//! are UI text (French). Utility effects (noise gate, EQ) are never touched unless a voice lists them.

use super::effects::EffectBank;

type Settings = &'static [(&'static str, &'static [(&'static str, f64)])];

pub struct Voice {
    pub name: &'static str,
    pub category: &'static str,
    pub description: &'static str,
    effects: Settings,
}

const fn voice(name: &'static str, category: &'static str, description: &'static str, effects: Settings) -> Voice {
    Voice { name, category, description, effects }
}

impl Voice {
    pub fn apply_to(&self, bank: &EffectBank) {
        for effect in bank.all.iter().filter(|e| !e.utility) {
            effect.reset_all();
        }
        for (id, values) in self.effects {
            let Some(effect) = bank.find(id) else { continue };
            effect.reset_all();
            for (param, value) in *values {
                if let Some(p) = effect.param(param) {
                    p.set(*value);
                }
            }
            effect.set_enabled(true);
        }
        bank.set_enabled(true);
    }
}

/// Grouped by category, in display order.
pub const VOICES: &[Voice] = &[
    voice("Naturelle", "Base", "Ta voix sans effet", &[]),
    voice("Monstre", "Personnages", "Grave et grondant", &[("pitch", &[("semitones", -7.0)]), ("distortion", &[("drive", 3.0), ("mix", 0.3)]), ("reverb", &[("room", 0.5), ("mix", 0.2)])]),
    voice("Démon", "Personnages", "Venu des profondeurs", &[("pitch", &[("semitones", -10.0)]), ("distortion", &[("drive", 6.0), ("mix", 0.45)]), ("chorus", &[("rate", 0.4), ("mix", 0.4)]), ("reverb", &[("room", 0.85), ("damping", 0.3), ("mix", 0.35)])]),
    voice("Géant", "Personnages", "Énorme et lent", &[("pitch", &[("semitones", -5.0)]), ("reverb", &[("room", 0.9), ("mix", 0.4)])]),
    voice("Écureuil", "Personnages", "Petite voix aiguë et rapide", &[("pitch", &[("semitones", 8.0)])]),
    voice("Enfant", "Personnages", "Un peu plus aigu", &[("pitch", &[("semitones", 4.0)])]),
    voice("Fantôme", "Personnages", "Souffle d'outre-tombe", &[("pitch", &[("semitones", 3.0), ("mix", 0.5)]), ("whisper", &[("mix", 0.5)]), ("chorus", &[("mix", 0.4)]), ("echo", &[("delay", 450.0), ("feedback", 0.35), ("mix", 0.3)]), ("reverb", &[("room", 0.95), ("damping", 0.2), ("mix", 0.55)])]),
    voice("Chuchoteur", "Personnages", "Que du souffle", &[("whisper", &[("mix", 1.0)]), ("reverb", &[("room", 0.3), ("mix", 0.15)])]),
    voice("Robot", "Machines", "Voix métallique classique", &[("robot", &[("frequency", 90.0)]), ("bitcrusher", &[("bits", 10.0), ("downsample", 2.0)])]),
    voice("Androïde", "Machines", "Synthétique mais humain", &[("pitch", &[("semitones", -2.0)]), ("robot", &[("frequency", 50.0), ("mix", 0.6)]), ("chorus", &[("mix", 0.35)]), ("reverb", &[("room", 0.3), ("mix", 0.15)])]),
    voice("Alien", "Machines", "Venu d'une autre galaxie", &[("pitch", &[("semitones", 5.0)]), ("vibrato", &[("rate", 7.0), ("depth", 2.0)]), ("robot", &[("frequency", 300.0), ("mix", 0.3)]), ("flanger", &[("mix", 0.4)])]),
    voice("Rétro 8-bit", "Machines", "Console des années 80", &[("bitcrusher", &[("bits", 4.0), ("downsample", 8.0)])]),
    voice("Radio", "Appareils", "Talkie-walkie qui grésille", &[("radio", &[("low", 500.0), ("high", 2800.0), ("drive", 4.0), ("noise", 0.08)])]),
    voice("Téléphone", "Appareils", "Vieux combiné", &[("radio", &[("low", 400.0), ("high", 3400.0), ("drive", 2.0), ("noise", 0.01)]), ("bitcrusher", &[("bits", 10.0), ("downsample", 3.0)])]),
    voice("Mégaphone", "Appareils", "Annonce dans la rue", &[("radio", &[("low", 700.0), ("high", 4000.0), ("drive", 12.0), ("noise", 0.0)]), ("reverb", &[("room", 0.6), ("mix", 0.2)])]),
    voice("Sous l'eau", "Appareils", "Bulles et pression", &[("muffle", &[("cutoff", 450.0), ("resonance", 3.0)]), ("vibrato", &[("rate", 2.0), ("depth", 3.0)])]),
    voice("Petite pièce", "Lieux", "Une chambre, léger et proche", &[("reverb", &[("room", 0.35), ("damping", 0.6), ("mix", 0.25)])]),
    voice("Grande salle", "Lieux", "Comme sur une scène", &[("reverb", &[("room", 0.75), ("damping", 0.4), ("mix", 0.4)])]),
    voice("Cathédrale", "Lieux", "Une queue longue et immense", &[("reverb", &[("room", 0.95), ("damping", 0.2), ("mix", 0.55)])]),
    voice("Stade", "Lieux", "La sono résonne au loin", &[("echo", &[("delay", 420.0), ("feedback", 0.3), ("mix", 0.35)]), ("reverb", &[("room", 0.9), ("mix", 0.45)])]),
    voice("Canyon", "Lieux", "Des répétitions qui s'éloignent", &[("echo", &[("delay", 380.0), ("feedback", 0.45), ("mix", 0.5)]), ("reverb", &[("room", 0.5), ("mix", 0.2)])]),
    voice("Grotte", "Lieux", "Humide, sombre et profond", &[("echo", &[("delay", 220.0), ("feedback", 0.35), ("mix", 0.35)]), ("reverb", &[("room", 0.85), ("damping", 0.3), ("mix", 0.45)])]),
    voice("Slapback", "Lieux", "Écho court façon rockabilly", &[("echo", &[("delay", 110.0), ("feedback", 0.15), ("mix", 0.45)])]),
];
