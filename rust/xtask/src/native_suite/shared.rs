use super::*;

/// The shared store's descriptor, read directly by offline consumers.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SharedDescriptorDocument {
    schema: String,
    members: std::collections::BTreeMap<String, uqm_rust::automation::NativeRetainedInput>,
}

/// The shared store's own descriptor bound, mirrored for offline readers.
const SHARED_DESCRIPTOR_LIMIT: u64 = 1024 * 1024;

/// Every logical shared member of a retained suite, verified against the
/// sealed descriptor.
///
/// `SharedInputs` resolves the members of one launched scenario. An offline
/// reader also needs the members of scenarios that never ran: their script
/// bytes are what says which obligations the suite still owed, and a replay
/// needs every input regardless of which scenario consumed it.
pub fn shared_members(
    snapshot: &crate::evidence::EvidenceReader,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let bytes = match snapshot.read("shared/descriptor.json") {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(std::collections::BTreeMap::new())
        }
        Err(error) => return Err(format!("read shared/descriptor.json: {error}")),
    };
    if bytes.len() as u64 > SHARED_DESCRIPTOR_LIMIT {
        return Err("shared descriptor exceeds its retained bound".into());
    }
    let descriptor: SharedDescriptorDocument = serde_json::from_slice(&bytes)
        .map_err(|error| format!("parse shared/descriptor.json: {error}"))?;
    if descriptor.schema != "uqm-native-shared-descriptor-v1" {
        return Err(format!(
            "shared descriptor schema {:?} is not uqm-native-shared-descriptor-v1",
            descriptor.schema
        ));
    }
    let mut members = std::collections::BTreeMap::new();
    for (logical, member) in &descriptor.members {
        let object = format!("shared/{}", member.relative_path);
        let bytes = snapshot
            .identity(&object)
            .map_err(|error| format!("read shared object {object}: {error}"))?;
        if member.relative_path != format!("objects/{}", member.sha256)
            || bytes.byte_length != member.byte_length
            || bytes.sha256 != member.sha256
        {
            return Err(format!(
                "shared object {object} differs from its descriptor"
            ));
        }
        members.insert(logical.clone(), object);
    }
    Ok(members)
}
