use super::{App, Draft, PRESETS};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const RECORD_SIZE: usize = 388;
const BANK_TRAILER: &[u8; 8] = b"PATCHEND";
const NAME: std::ops::Range<usize> = 0..16;
const VOLUME: usize = 20;
const ORDER: std::ops::Range<usize> = 34..44;
const ENABLED: std::ops::Range<usize> = 44..54;
const MODELS: std::ops::Range<usize> = 54..64;
pub const MODEL_SLOTS: [(usize, u8); 3] = [(3, 30), (4, 90), (5, 90)];
pub const FACTORY_BANK: &str = r"D:\M-EFCS\data\flutter_assets\lib\resources\bin\tankPro\tankPro_am4_preset.bin";

pub fn read(path: &Path, bank: bool) -> Result<Vec<(Draft, Vec<u8>)>, String> {
    let count = if bank { usize::from(PRESETS) } else { 1 };
    let limit = count * RECORD_SIZE + BANK_TRAILER.len() + 1;
    let mut data = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit as u64).read_to_end(&mut data))
        .map_err(|error| format!("Could not read the preset file. {error}"))?;
    decode(&data, bank)
}

fn decode(data: &[u8], bank: bool) -> Result<Vec<(Draft, Vec<u8>)>, String> {
    let count = if bank { usize::from(PRESETS) } else { 1 };
    let expected = RECORD_SIZE * count;
    let body = match data.strip_suffix(BANK_TRAILER) {
        Some(body) if body.len() == expected => body,
        _ if !bank && data.len() == RECORD_SIZE => data,
        _ => {
            let kind = if bank { "bank of 120 presets" } else { "single preset" };
            return Err(format!("Choose a valid Tank Pro {kind} file."));
        }
    };
    body.chunks_exact(RECORD_SIZE)
        .map(|record| Ok((parse_record(record)?, record.to_vec())))
        .collect()
}

pub fn parameters(record: &[u8]) -> [[i16; 12]; 10] {
    std::array::from_fn(|block| std::array::from_fn(|knob| {
        let start = 64 + 24 * block + 2 * knob;
        i16::from_le_bytes([record[start], record[start + 1]])
    }))
}

fn parse_record(record: &[u8]) -> Result<Draft, String> {
    if record.len() != RECORD_SIZE {
        return Err("The preset record has the wrong size.".into());
    }
    let order = std::array::from_fn(|index| usize::from(record[ORDER.start + index]));
    if !valid_order(order) || record[ENABLED].iter().any(|&state| state > 1) {
        return Err("A preset contains an invalid signal chain or effect switch.".into());
    }
    Ok(Draft {
        name: record[NAME].iter().copied().take_while(|&byte| byte != 0).map(char::from).collect(),
        volume: record[VOLUME],
        pan: i16::from_le_bytes([record[18], record[19]]),
        bpm: i16::from_le_bytes([record[22], record[23]]),
        parameters: parameters(record),
        order,
        enabled: std::array::from_fn(|index| record[ENABLED.start + index] == 1),
        models: std::array::from_fn(|index| record[MODELS.start + index]),
    })
}

fn valid_order(mut order: [usize; 10]) -> bool {
    order.sort_unstable();
    order == [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
}

pub fn update(source: &[u8], draft: &Draft) -> Result<Vec<u8>, String> {
    let old = parse_record(source)?;
    let mut record = source.to_vec();
    if draft.name != old.name {
        let name = draft.name.trim();
        let mut encoded = Vec::new();
        for character in name.chars() {
            let byte = u8::try_from(u32::from(character))
                .ok().filter(|&byte| byte >= 32)
                .ok_or("Use letters, numbers, or punctuation supported by the pedal for the preset name.")?;
            encoded.push(byte);
        }
        if encoded.is_empty() || encoded.len() > NAME.len() {
            return Err("Use 1 to 16 characters for the preset name.".into());
        }
        record[NAME].fill(0);
        record[..encoded.len()].copy_from_slice(&encoded);
    }
    if draft.volume != old.volume && draft.volume > 100 {
        return Err("Preset volume must be between 0 and 100.".into());
    }
    if !valid_order(draft.order) {
        return Err("Each effect must appear exactly once in the signal chain.".into());
    }
    record[VOLUME] = draft.volume;
    record[18..20].copy_from_slice(&draft.pan.to_le_bytes());
    record[22..24].copy_from_slice(&draft.bpm.to_le_bytes());
    for (bytes, value) in record[64..304].chunks_exact_mut(2).zip(draft.parameters.iter().flatten()) {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    for index in 0..10 {
        record[ORDER.start + index] = draft.order[index] as u8;
        record[ENABLED.start + index] = u8::from(draft.enabled[index]);
    }
    for index in [0, 1, 2, 6, 7, 8, 9] {
        if draft.models[index] != old.models[index] {
            if usize::from(draft.models[index]) >= super::hardware::models(index).len() {
                return Err("Unknown effect model.".into());
            }
            record[MODELS.start + index] = draft.models[index];
        }
    }
    for (effect, slots) in MODEL_SLOTS {
        if draft.models[effect] != old.models[effect] {
            if draft.models[effect] >= slots {
                return Err("A selected model slot is out of range.".into());
            }
            record[MODELS.start + effect] = draft.models[effect];
        }
    }
    Ok(record)
}

pub fn write(path: &Path, records: &[Vec<u8>], bank: bool) -> Result<(), String> {
    let expected = if bank { usize::from(PRESETS) } else { 1 };
    if records.len() != expected || records.iter().any(|record| record.len() != RECORD_SIZE) {
        return Err("The export is missing one or more full preset records.".into());
    }
    let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temporary = parent.join(format!(".pedal-export-{}-{nonce}.tmp", std::process::id()));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&temporary)
        .map_err(|error| format!("Could not create the export. {error}"))?;
    let result = (|| {
        for record in records {
            file.write_all(record)?;
        }
        if bank {
            file.write_all(BANK_TRAILER)?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Could not save the preset export. {error}"));
    }
    Ok(())
}

impl App {
    pub(super) fn store_offline(&mut self, slot: u16) -> bool {
        let record = match self.draft_raw.as_deref().map(|source| update(source, &self.draft)).transpose() {
            Ok(record) => record,
            Err(error) => {
                self.message(error, true);
                return false;
            }
        };
        self.offline.insert(slot, self.draft.clone());
        if let Some(record) = record {
            if slot == self.slot {
                self.draft_raw = Some(record.clone());
            }
            self.offline_raw.insert(slot, record);
        } else {
            self.offline_raw.remove(&slot);
        }
        true
    }

    pub(super) fn import_offline(&mut self, path: &Path, bank: bool) {
        match read(path, bank) {
            Ok(presets) => {
                let count = presets.len();
                let first = if bank { 1 } else { self.slot };
                for (index, (draft, record)) in presets.into_iter().enumerate() {
                    let slot = first + index as u16;
                    self.offline.insert(slot, draft);
                    self.offline_raw.insert(slot, record);
                }
                self.load_offline(self.slot);
                let message = if bank { format!("{count} presets imported into the offline library.") }
                    else { "Preset imported into the offline library.".into() };
                self.message(message, false);
            }
            Err(error) => self.message(error, true),
        }
    }

    pub(super) fn export_offline(&mut self, path: &Path, bank: bool) {
        let result = (|| {
            let records = if bank {
                (1..=PRESETS).map(|slot| {
                    let draft = self.offline.get(&slot).ok_or("Import a complete preset bank first.")?;
                    let record = self.offline_raw.get(&slot).ok_or("Import a complete preset bank first.")?;
                    update(record, draft)
                }).collect::<Result<Vec<_>, String>>()?
            } else {
                let record = self.draft_raw.as_deref().ok_or("Import a full preset record first.")?;
                vec![update(record, &self.draft)?]
            };
            write(path, &records, bank)
        })();
        match result {
            Ok(()) => self.message(if bank { "Offline bank exported." } else { "Offline preset exported." }.into(), false),
            Err(error) => self.message(error, true),
        }
    }

    pub(super) fn swap_offline(&mut self, destination: u16) {
        let source = self.slot;
        let first = self.offline.get(&source).cloned().unwrap_or_else(|| Draft::demo(source));
        let second = self.offline.get(&destination).cloned().unwrap_or_else(|| Draft::demo(destination));
        self.offline.insert(destination, first);
        self.offline.insert(source, second);
        let raw_first = self.offline_raw.remove(&source);
        let raw_second = self.offline_raw.remove(&destination);
        if let Some(record) = raw_first {
            self.offline_raw.insert(destination, record);
        }
        if let Some(record) = raw_second {
            self.offline_raw.insert(source, record);
        }
        self.load_offline(source);
        self.message("Offline preset slots swapped.".into(), false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut record = vec![0; RECORD_SIZE];
        record[..4].copy_from_slice(b"Demo");
        record[VOLUME] = 30;
        record[ORDER].copy_from_slice(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
        record[215] = 173;
        record
    }

    #[test]
    fn export_preserves_unmapped_fields() {
        let original = sample();
        let mut draft = parse_record(&original).unwrap();
        draft.name = "Café".into();
        draft.order.swap(2, 3);
        draft.enabled[4] = true;
        draft.models[4] = 7;
        draft.models[1] = 3;
        draft.parameters[1][0] = -50;
        draft.pan = -42;
        draft.bpm = 120;
        let edited = update(&original, &draft).unwrap();
        assert_eq!(edited[215], original[215]);
        let readback = parse_record(&edited).unwrap();
        assert_eq!(readback.name, draft.name);
        assert_eq!(readback.order, draft.order);
        assert!(readback.enabled[4]);
        assert_eq!(readback.models[4], 7);
        assert_eq!(readback.parameters[1][0], -50);
        assert_eq!(readback.models[1], 3);
        assert_eq!(readback.pan, -42);
        assert_eq!(readback.bpm, 120);
    }

    #[test]
    fn accepts_a_complete_bank_and_rejects_truncated_files() {
        let mut bank = sample().repeat(usize::from(PRESETS));
        bank.extend(BANK_TRAILER);
        assert_eq!(decode(&bank, true).unwrap().len(), usize::from(PRESETS));
        assert!(decode(&bank[..bank.len() - 1], true).is_err());
        assert!(decode(&sample(), false).is_ok());
    }
}
