use crate::resolve::Version;

pub(super) struct Signature {
    namespace: &'static str,
    name: &'static str,
    version: &'static str,
    section: &'static str,
    pub archive_sha256: &'static str,
    files: &'static [(&'static str, &'static str)],
    pub dependencies: &'static [&'static str],
}

impl Signature {
    pub fn version(&self) -> Version {
        Version {
            namespace: self.namespace.into(),
            name: self.name.into(),
            version: self.version.into(),
        }
    }

    pub fn matches_identity(&self, version: &Version) -> bool {
        self.namespace == version.namespace
            && self.name == version.name
            && self.version == version.version
    }

    pub fn matches_layout(&self, section: &str, files: &[(&str, &str)]) -> bool {
        self.section == section
            && self.files.len() == files.len()
            && self.files.iter().all(|(path, _)| {
                files
                    .iter()
                    .any(|(_, relative)| relative.eq_ignore_ascii_case(path))
            })
    }

    pub fn matches_payload<E>(
        &self,
        files: &[(&str, &str)],
        mut fingerprint: impl FnMut(&str) -> Result<String, E>,
    ) -> Result<bool, E> {
        for (file, relative) in files {
            if let Some((_, expected)) = self
                .files
                .iter()
                .find(|(path, _)| relative.eq_ignore_ascii_case(path))
                && fingerprint(file)? != *expected
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

// These signatures come from exact Thunderstore archives. Only immutable
// runtime payload files are compared. Package docs and user settings are outside the signature.
pub(super) const SIGNATURES: &[Signature] = &[
    Signature {
        namespace: "notnotnotswipez",
        name: "MoreCompany",
        version: "1.14.0",
        section: "plugins",
        archive_sha256: "dba111a2744478ce927cf2493ace871214c11339f3a6768bdc552b1d5554a1dc",
        files: &[(
            "MoreCompany.dll",
            "d1947db8908fdf5b2d20a3e40c571099c656f6880434594e6997b20ec57b7fd7",
        )],
        dependencies: &["BepInEx-BepInExPack-5.4.2100"],
    },
    Signature {
        namespace: "Kaza",
        name: "GamblingMachineAtTheCompanyFork",
        version: "1.3.0",
        section: "plugins",
        archive_sha256: "aeebeb20a08e022fc77e99f8af6a831535df9be2574db165666c51161fd5406c",
        files: &[
            (
                "GamblersMod.dll",
                "0659996b6ca24d2b8c4b9e833f300e6ffabdc44f05358446464266a4ecd7610c",
            ),
            (
                "gamblingmachinebundle",
                "2157d74346cd708f8240ca569789f758cdbdc6dac2cdf68dbd131dde345fe3a9",
            ),
        ],
        dependencies: &["BepInEx-BepInExPack-5.4.2100"],
    },
    Signature {
        namespace: "Evaisa",
        name: "FixPluginTypesSerialization",
        version: "1.1.4",
        section: "patchers",
        archive_sha256: "384860a6d2caa788f75498645527fe9a85f61e45a2c2ac8a7ce034e7b1ad8329",
        files: &[
            (
                "FixPluginTypesSerialization.dll",
                "22d0ed164e740173cdf01f66b4abfcb070b73c95846f857bcb9351826f817d6c",
            ),
            (
                "Microsoft.Deployment.Compression.Cab.dll",
                "396d5c26a253cd68b880620391a2ac46881995ab8374aa65315a2c250c18b88f",
            ),
            (
                "Microsoft.Deployment.Compression.dll",
                "3077b23b8637bb07e4abf83f03613e56e324d28475694b93e8bf74130e88909c",
            ),
        ],
        dependencies: &[],
    },
    Signature {
        namespace: "malco",
        name: "Lategame_Upgrades",
        version: "3.14.3",
        section: "plugins",
        archive_sha256: "4dfe86759b7edd883fe048f253e81dd4240398d6eaa61b7add696fcb77b105cf",
        files: &[
            (
                "MoreShipUpgrades.dll",
                "33306f6a8ee2d8e2dbf5a53d43b784b9d92a066c46d5787d211fed3b629e207c",
            ),
            (
                "shipupgrades",
                "00c098a98d135897cb6232d1e4501723b9d92e89b4098967509297ceacad0df5",
            ),
        ],
        dependencies: &[
            "BepInEx-BepInExPack-5.4.2100",
            "Evaisa-LethalLib-1.2.0",
            "Evaisa-HookGenPatcher-0.0.5",
            "Sigurd-CSync-5.0.1",
            "Rune580-LethalCompany_InputUtils-0.7.7",
            "WhiteSpike-Interactive_Terminal_API-1.3.0",
        ],
    },
    Signature {
        namespace: "Evaisa",
        name: "LethalLib",
        version: "1.2.0",
        section: "plugins",
        archive_sha256: "ba013e1282c503c2b1170eefaee0a770fc031485f28dea40da32a4bdbbffb180",
        files: &[
            (
                "LethalLib.dll",
                "28fde57d12bf14222c916d81fbc9995608639857f3c5e9dd712dd6424efa45bc",
            ),
            (
                "lethallib",
                "de966b79f49e9af0eda2dfc4aebc8ef5fe55f5b0047508e28a0e2992c8a694b0",
            ),
        ],
        dependencies: &[
            "BepInEx-BepInExPack-5.4.2100",
            "Evaisa-HookGenPatcher-0.0.5",
            "MonoDetour-MonoDetour_BepInEx_5-0.6.3",
        ],
    },
    Signature {
        namespace: "Evaisa",
        name: "HookGenPatcher",
        version: "0.0.5",
        section: "patchers",
        archive_sha256: "7081c8845daf3cd927682106c128b06f29488d61298616a8c82906302da86c6b",
        files: &[
            (
                "BepInEx.MonoMod.HookGenPatcher.dll",
                "95fe40f8b8c49a991b9e69a1a1898575735c478ea6715a8f71f70bfc214d0b2b",
            ),
            (
                "MonoMod.dll",
                "cc7a1093d6ead17f75545c8d8cc455fdafcb1aca48d9b887735cc21095833bb8",
            ),
            (
                "MonoMod.RuntimeDetour.HookGen.dll",
                "79b2c4cef86328a482f4edc9a5973895f19d3f59566d4b57b0080bdf1872e802",
            ),
        ],
        dependencies: &[],
    },
    Signature {
        namespace: "Sigurd",
        name: "CSync",
        version: "5.0.1",
        section: "plugins",
        archive_sha256: "7ea07a05a03408f6f5c6fb3966a2b445fcb19030dcc3e9ed2815abc4cbb76892",
        files: &[(
            "com.sigurd.csync.dll",
            "f8719ae74743da178b7e95693fb5235411b7788889a3c68269b118f50c5c7da6",
        )],
        dependencies: &[
            "BepInEx-BepInExPack-5.4.2100",
            "Evaisa-FixPluginTypesSerialization-1.1.1",
        ],
    },
    Signature {
        namespace: "Rune580",
        name: "LethalCompany_InputUtils",
        version: "0.7.14",
        section: "plugins",
        archive_sha256: "1bb056d06b07ebd5a3b108fc7b52197ab2ac404ff33578e998c56c9976ea95cc",
        files: &[
            (
                "LethalCompanyInputUtils.dll",
                "8ad8bfcffe5f73b05f2f233f22968a794597c2ecf5776766a832284dac105c1a",
            ),
            (
                "LethalCompanyInputUtils.pdb",
                "ab2e4f26f4fa948808b38e103a58774b17dfc186621cdd9a9359ea6c474c8abd",
            ),
            (
                "AssetBundles/ui-assets",
                "d5b288af031101643fabe662275af3660419edab541aa2654151261047eb0b88",
            ),
            (
                "Locale/en_US.json",
                "d967eba7009bb24a0aad279157392fbc1c7c446a3ebd6c45cf047134d4cc1b46",
            ),
            (
                "Locale/zh_CN.json",
                "9d174d1b3440dc4d841dcbba4578b7e34c4e701e45b3cdd4d56a7d4f0fc41d1e",
            ),
            (
                "Locale/ru_RU.json",
                "8e12507eb6ef47cf9b50ba0b68e7c0071c037cd2fe8ac4a6eec6a41baffb8cc1",
            ),
        ],
        dependencies: &["BepInEx-BepInExPack-5.4.2305"],
    },
    Signature {
        namespace: "WhiteSpike",
        name: "Interactive_Terminal_API",
        version: "1.3.3",
        section: "plugins",
        archive_sha256: "dcb969e1ea831a4c3e56320f7f395eea875a9d41d47f4e355529d8bb516f277c",
        files: &[(
            "InteractiveTerminalAPI.dll",
            "981c2874ab1af36b06b5ca18a171d521f1d25694fce7764cfa1058da03c4ff77",
        )],
        dependencies: &[
            "BepInEx-BepInExPack-5.4.2100",
            "Rune580-LethalCompany_InputUtils-0.7.3",
        ],
    },
];
