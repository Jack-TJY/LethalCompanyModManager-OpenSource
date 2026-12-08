use clrmeta::{Metadata, MetadataRoot, StreamHeader, TableId, TablesHeader, reader::Reader};
use object::{
    FileKind,
    pe::IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR,
    read::pe::{ImageNtHeaders, PeFile},
};

pub(super) struct PluginMetadata {
    pub guids: Vec<String>,
    pub uses_config: bool,
}

pub(super) fn plugins(bytes: &[u8]) -> Option<PluginMetadata> {
    let data = match FileKind::parse(bytes).ok()? {
        FileKind::Pe32 => cli_metadata(
            &PeFile::<object::pe::ImageNtHeaders32>::parse(bytes).ok()?,
            bytes,
        ),
        FileKind::Pe64 => cli_metadata(
            &PeFile::<object::pe::ImageNtHeaders64>::parse(bytes).ok()?,
            bytes,
        ),
        _ => return None,
    }?;
    let metadata = parse_metadata(data)?;
    let uses_config = metadata.member_refs.iter().any(|reference| {
        let Some((namespace, name)) = bepinex_type(&metadata, &reference.class) else {
            return false;
        };
        matches!(
            (namespace, name, metadata.strings.get(reference.name)),
            (
                "BepInEx.Configuration",
                "ConfigFile",
                Ok("Bind" | "AddSetting" | "Wrap" | ".ctor")
            ) | ("BepInEx", "BaseUnityPlugin", Ok("get_Config"))
        )
    });
    let guids = metadata
        .custom_attributes
        .iter()
        .filter_map(|attribute| {
            if attribute.parent.table != Some(TableId::TypeDef)
                || metadata.get_type_def(attribute.parent.row).is_none()
                || attribute.attr_type.table != Some(TableId::MemberRef)
            {
                return None;
            }
            let reference = metadata
                .member_refs
                .get(attribute.attr_type.row.checked_sub(1)? as usize)?;
            if bepinex_type(&metadata, &reference.class) != Some(("BepInEx", "BepInPlugin"))
                || metadata.strings.get(reference.name).ok()? != ".ctor"
                || metadata.blobs.get(reference.signature).ok()? != [0x20, 3, 1, 0x0e, 0x0e, 0x0e]
            {
                return None;
            }
            // A BepInPlugin constructor has three serialized string arguments. The first is the GUID.
            let blob = metadata
                .blobs
                .get(attribute.value)
                .ok()?
                .strip_prefix(&[1, 0])?;
            let mut reader = Reader::new(blob);
            let size = reader.read_compressed_uint().ok()? as usize;
            let guid = std::str::from_utf8(reader.read_bytes(size).ok()?).ok()?;
            valid_guid(guid).then(|| guid.to_ascii_lowercase())
        })
        .collect();
    Some(PluginMetadata { guids, uses_config })
}

fn bepinex_type<'a>(
    metadata: &'a Metadata,
    reference: &clrmeta::CodedIndex,
) -> Option<(&'a str, &'a str)> {
    if reference.table != Some(TableId::TypeRef) {
        return None;
    }
    let owner = metadata.get_type_ref(reference.row)?;
    if owner.resolution_scope.table != Some(TableId::AssemblyRef) {
        return None;
    }
    let assembly = metadata
        .assembly_refs
        .get(owner.resolution_scope.row.checked_sub(1)? as usize)?;
    if !matches!(
        metadata.strings.get(assembly.name).ok()?,
        "BepInEx" | "BepInEx.Core" | "BepInEx.Unity.Mono"
    ) {
        return None;
    }
    Some((
        metadata.strings.get(owner.type_namespace).ok()?,
        metadata.strings.get(owner.type_name).ok()?,
    ))
}

pub(super) fn valid_guid(guid: &str) -> bool {
    !guid.is_empty()
        && guid.len() <= 255
        && guid
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn cli_metadata<'a, Pe: ImageNtHeaders>(pe: &PeFile<'a, Pe>, bytes: &'a [u8]) -> Option<&'a [u8]> {
    let sections = pe.section_table();
    let header = pe
        .data_directory(IMAGE_DIRECTORY_ENTRY_COM_DESCRIPTOR)?
        .data(bytes, &sections)
        .ok()?;
    let rva = u32::from_le_bytes(header.get(8..12)?.try_into().ok()?);
    let size = u32::from_le_bytes(header.get(12..16)?.try_into().ok()?) as usize;
    if size > 4 * 1024 * 1024 {
        return None;
    }
    sections.pe_data_at(bytes, rva)?.get(..size)
}

fn parse_metadata(data: &[u8]) -> Option<Metadata> {
    let root = MetadataRoot::parse(data).ok()?;
    // Check all stream extents and reject impossible counts before the parser reserves table storage.
    for stream in &root.streams {
        let end = stream.offset.checked_add(stream.size)? as usize;
        if end > data.len() {
            return None;
        }
    }
    let stream = root.tables_stream()?;
    let start = stream.offset as usize;
    let mut reader = Reader::new(data.get(start..start + stream.size as usize)?);
    let header = TablesHeader::parse(
        &mut reader,
        stream.name == StreamHeader::TABLES_UNCOMPRESSED,
    )
    .ok()?;
    let rows = header
        .row_counts
        .iter()
        .map(|&count| u64::from(count))
        .sum::<u64>();
    if rows > 100_000 || rows > (reader.remaining() / 2) as u64 {
        return None;
    }
    Metadata::parse(data).ok()
}
