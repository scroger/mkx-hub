//! Signatures of selected MKX builds and locally reviewed mod packages.
//! Knowing the identity is not evidence that mods work together or are safe.
use crate::{Kind, Package, Status};
use std::io;

pub(super) const RETAIL: &str = "Binaries/Retail";
pub(super) const LOADER: &str = "Binaries/Retail/dinput8.dll";
pub(super) const MIGOTO: &str = "Binaries/Retail/z_3dmigoto.asi";
pub(super) const FRAME_INI: File = File(
    "Binaries/Retail/MKXFrameLab.ini",
    738,
    "ecb601ad8ea29f6b55407d1122c47f9cda494b30be1bb1bc4330d84664507d46",
);
pub(super) const BUNDLED: File = File(
    LOADER,
    2558176,
    "f85af01776718fada6c3fb555b47d85239c3e81e0221f4af479983e5afa85776",
);

/// Relative target, byte length, SHA-256. For a patch this describes its input
/// delta. Output and original hashes are fixed separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct File(pub &'static str, pub u64, pub &'static str);

#[derive(Clone, Debug)]
pub(super) struct Recipe {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub files: Vec<File>,
    pub loader: Option<File>,
}

impl Recipe {
    pub(super) fn alternate(&self) -> Option<&'static Recipe> {
        (self.kind == Kind::FrameLab)
            .then(|| {
                all()
                    .iter()
                    .find(|r| r.kind == Kind::FrameLab && self.id != r.id)
            })
            .flatten()
    }

    pub(super) fn other_core(&self, file: File) -> Option<File> {
        if file.0 != "Binaries/Retail/MKXFrameLab_core.dll" {
            return None;
        }
        self.alternate()?
            .files
            .iter()
            .copied()
            .find(|f| f.0 == file.0 && f.2 != file.2)
    }

    /// Two-file Replay receipts from the previous preview can still be
    /// rolled back. New installations require a complete, supplied package.
    pub(super) fn legacy_replay(&self) -> Option<Self> {
        if self.id != "frame-lab-replay" || self.files.last() != Some(&FRAME_INI) {
            return None;
        }
        let mut old = self.clone();
        old.files.pop();
        Some(old)
    }

    fn new(
        id: &'static str,
        name: &'static str,
        kind: Kind,
        files: &[File],
        loader: Option<File>,
    ) -> Self {
        Self {
            id,
            name,
            kind,
            files: files.to_vec(),
            loader,
        }
    }

    pub(super) fn package(&self, status: Status) -> Package {
        Package {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            kind: self.kind,
            status,
            files: self.files.iter().map(|f| f.0.to_owned()).collect(),
            conflicts: vec![],
            size: self.files.iter().map(|f| f.1).sum(),
            sha256: self.files[0].2.to_owned(),
            online: Default::default(),
            compatibility_note: String::new(),
            naming: crate::names::Naming::Automatic,
            attribution: Default::default(),
            requires: vec![],
            runtimes: crate::package::inferred_runtimes(self.files.iter().map(|p| p.0)),
            import_key: self.id.to_owned(),
            loader: self.loader.map(|f| f.2.to_owned()),
        }
    }

    pub(super) fn dependency(&self, file: File) -> bool {
        self.id == "raiden-gold" && file.0 == MIGOTO
    }

    /// Settings are not an identity for a module. In particular d3dx.ini
    /// is an integral part of a reviewed shader bundle, not a preference.
    pub(super) fn user_settings(&self, file: File) -> bool {
        matches!(
            (self.kind, file.0),
            (Kind::FrameLab, "Binaries/Retail/MKXFrameLab.ini")
                | (Kind::Hook, "Binaries/Retail/MKXHook.ini")
        )
    }

    pub(super) fn installed(&self, file: File) -> File {
        if self.kind == Kind::Patch {
            *OUTPUT
                .iter()
                .find(|f| f.0 == file.0)
                .expect("catalogued patch output")
        } else {
            file
        }
    }
    pub(super) fn raw(&self, file: File) -> String {
        if self.kind == Kind::Patch {
            format!("{}.xdelta", file.0)
        } else {
            file.0.to_owned()
        }
    }
}
pub(super) fn find(id: &str) -> io::Result<&'static Recipe> {
    all()
        .iter()
        .find(|p| p.id == id)
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}
pub(super) fn all() -> &'static [Recipe] {
    static RECIPES: std::sync::OnceLock<Vec<Recipe>> = std::sync::OnceLock::new();
    RECIPES.get_or_init(known)
}
pub(super) fn original(path: &str) -> Option<File> {
    #[cfg(test)]
    if path == "Asset/CHAR_Fixture_B.xxx" {
        // The small synthetic base used by the recovery tests.
        return Some(File(
            "Asset/CHAR_Fixture_B.xxx",
            272,
            "2ef8bbf6a4144991b6f804cd8c1d0ca81a32de485425e4c1643ca56330162ffd",
        ));
    }
    crate::stock::lookup(path).map(|(name, len, sha)| File(name, len, sha))
}

// These signatures identify distinct costume variants. Recognition is
// independent of whether a particular MKX installation can load a variant.
const COSTUMES: [File; 4] = [
    File(
        "Asset/CHAR_Raiden_B.xxx",
        41111552,
        "700e153878c620a48d4a475f7e8a29dee1c6e32d2878cd6ebc907a2b3e7a2de3",
    ),
    File(
        "Asset/CHAR_Raiden_B.xxx",
        41011200,
        "5f1646b37220424bbbd27de26d48199ff81ea5bcf73e907f8ab96095bbc46946",
    ),
    File(
        "Asset/CHAR_Raiden_C.xxx",
        47349760,
        "073dafd54085a9ed0482c17a941fe4462d68077eef30eb81f29f4e9eb3bc5bdd",
    ),
    File(
        "Asset/CHAR_Reptile_N.xxx",
        36438016,
        "0f236953e50c82d5514049b57dc533290cab23b59730650c403bd16f26e9e62f",
    ),
];

const OUTPUT: &[File] = &[
    File(
        "Asset/BGND_TrainingRoom.xxx",
        131072,
        "4ee6ab41b0b1799da4e7a33d378cb45f7f2a1a675a9a8ac4634760b5d2342fcd",
    ),
    File(
        "Asset/BGND_TrainingRoom_MapAssets.xxx",
        68812800,
        "8b6cae5c48716c877565342173d2c555ffe80e93a10222a9e8a9008d2f1d226c",
    ),
    File(
        "Asset/BGND_TrainingRoom_ScriptAssets.xxx",
        201261056,
        "e7e14dfbe27ccdcc38cfb445a823d521bc8e92183efc00a9052d6308a0ba9848",
    ),
    File(
        "Asset/ui_ps_ArenaSelect.xxx",
        5472256,
        "49e074a11a398ed51bd8d94e9bb64499c2c1ef99da42a2659e044c793c0c26a3",
    ),
    File(
        "Asset/Char_Triborg_A.xxx",
        55738368,
        "348668fc6b159bb5ec1feec90ba5d8622bfc4cd9f6efdaef3e939126bf5d0696",
    ),
];
#[rustfmt::skip]
const RED:&[File]=&[
File("Binaries/Retail/ShaderFixes/024db616a8e69561-ps.txt",47088,"8cfaf0cbc2b5e7a2dba7e9508015c3b897faaf69b40ddd195597f92be9549cfd"),
File("Binaries/Retail/ShaderFixes/0b1843660c560ff3-ps.txt",33653,"2ee12114c0d5896f40c4d3eb22ab50e8bb6b607e312c1847b64d0167a86f8856"),
File("Binaries/Retail/ShaderFixes/12a22b6a70991474-ps_replace.bin",17824,"310f729903e662664bfc709d2c3f4c800fe4862c04beb9784a03a12a4f493979"),
File("Binaries/Retail/ShaderFixes/1692e5a9651437fc-ps_replace.bin",1360,"b1c2d43b1886a4250767a46648467b6578bea9633fe9c1ff1afc62b84e9011a0"),
File("Binaries/Retail/ShaderFixes/1db0afa02de0b97d-ps.txt",12334,"e983b29c944e929dad06388cd8c81acc8a8d54ac1fe36926df8c0332fa54d759"),
File("Binaries/Retail/ShaderFixes/21f128c3f870176e-ps_replace.bin",26840,"577224c58d450327d6e872c612487008d24356c48b8275a395e234086943bbb1"),
File("Binaries/Retail/ShaderFixes/21f381bb3eedf9d4-ps_replace.bin",1672,"2bb2812b5b9e838363ec98c2da0e38823ad5bde8866cc411cf8a897eeea21193"),
File("Binaries/Retail/ShaderFixes/2793d2cdbd2e9679-ps_replace.bin",1604,"624351bbc50c496b8917d89ce24c96a4ec4be742578a4a1004504d20e398b5ac"),
File("Binaries/Retail/ShaderFixes/2d5dd61c144fbffe-ps.txt",16529,"3181e3446862ca94955c6bf66fb4cbbca2fd0d7c58884560a5a1478b0aa8049b"),
File("Binaries/Retail/ShaderFixes/2e4fd724289d72b6-ps.txt",10981,"1a9d8f612483274b79a91c1790b69e5e9022f590d63cd1c1b5081ad17121b99f"),
File("Binaries/Retail/ShaderFixes/2edd48f277ffbdf1-ps_replace.bin",1604,"478254491700138dd4d2d0fd0c63037c2598f21adee79367cb34cb1ad00cd5b7"),
File("Binaries/Retail/ShaderFixes/3d24c6651249df6e-ps.txt",15475,"0bf40dc983ba2f868a244b1bf3c2e8b13f821f54455bd6e841fcd5576aa1e242"),
File("Binaries/Retail/ShaderFixes/47ac354567d1ae60-ps_replace.bin",17056,"e3dd54482cd08efa59bdbc4544d7ce39618cee7a1442b99144d6b7ddf341681b"),
File("Binaries/Retail/ShaderFixes/4c9a88f74004cd67-ps_replace.bin",25772,"5df22d2d86caba5ee3100f310ce320f486d18c062b670cbd8f8dc7d42a727c48"),
File("Binaries/Retail/ShaderFixes/527bd611d7fd7bec-ps_replace.bin",1604,"998c0731b7be0bf21c6d86d933af63cc0f4f4dd94e88ddef191a39cffae54063"),
File("Binaries/Retail/ShaderFixes/583f3e88e9093415-ps.txt",11825,"c11162ff770c045bb582b42e1f117e936f59f5009a4ccafce5b844b9ac0ae17a"),
File("Binaries/Retail/ShaderFixes/618b6dbac430a114-ps_replace.bin",17592,"91abe723486c3f1d424f0f3bba8377542f9bbfa71c922d8fe677fdc91e0fd6de"),
File("Binaries/Retail/ShaderFixes/6395138dedfe855c-ps.txt",33760,"55b12d63e34457a0206bf8cc74da1dd8471f8a1ab60a42725ec9e94f4111f386"),
File("Binaries/Retail/ShaderFixes/6cdc194abdb9b0f7-ps.txt",11065,"f17a3424daf0a72a75803b9fa49b8e73ce9220d1cf2b8e25027971c52568ae6d"),
File("Binaries/Retail/ShaderFixes/6e66fc27f0b999a4-ps.txt",14055,"7916ec131779d3ea17f83b6fb5579e602b12d674273cd5f8f5debcb04435de7e"),
File("Binaries/Retail/ShaderFixes/710a3209710fdd0d-ps_replace.bin",27832,"454ac3d9a37fe8c6835342b89d5a37269a3e2ee2f12a632fbf12c96795350e3b"),
File("Binaries/Retail/ShaderFixes/72438b15f59356bb-ps_replace.bin",1672,"86e580bc4394f515852a285f7f08ee0557c733b1300f2d86d0e1392be65fe4bd"),
File("Binaries/Retail/ShaderFixes/780e4b5d701950a7-ps_replace.bin",28116,"e5b67ff6a98df71badfa549407a1646274f45ff1dc614dc0d470303696d0d481"),
File("Binaries/Retail/ShaderFixes/7849c71d596646a3-ps_replace.bin",1672,"3be9f9abe3517bd4c035288a682b402e5bf0ab8ed29e4a6e204390917d4665db"),
File("Binaries/Retail/ShaderFixes/906f56a96a5a8233-ps_replace.bin",25448,"14d07eb2781e447307f8abe4c0656b7479a3b5fa6f3eae021feca87ceab93efb"),
File("Binaries/Retail/ShaderFixes/913214313c39b2c9-ps_replace.bin",18088,"e08d9b133d1c9d1705732d74f46be2102f2ef9c8843f558794aa3cbba7a9b9a2"),
File("Binaries/Retail/ShaderFixes/9ad695c307b29a1a-ps.txt",10859,"6ee039c9ca799d49179d22c496fb450a42d3acb3ef4ff2cec0bff237aee93d34"),
File("Binaries/Retail/ShaderFixes/9ca7ef33945f6688-ps.txt",47864,"e312d852f016ec3587774e965deb6d377d215d079affc9f3d349648e242b9ce0"),
File("Binaries/Retail/ShaderFixes/9fc01267b7e0d68b-ps.txt",12981,"fadb32fa559d9d160555b9d5b2b8a66a51fc93e630372a01d801c1616c8b9ae0"),
File("Binaries/Retail/ShaderFixes/a2e78d955d0c6233-ps_replace.bin",1672,"5988d5bb3c412302b4a82601ea1b8a7968286d229bdd104fd4fd1ef4b5956f73"),
File("Binaries/Retail/ShaderFixes/a66dbd50c497bd78-ps.txt",14657,"f9b0c2ef48565cc57981217f1936e73368b8b96e01721dfb3eba9b31b8f4c55b"),
File("Binaries/Retail/ShaderFixes/ababb0f2ead57a58-ps.txt",13735,"ab2bf9e6aef5de420c7201ef58ba2abcaeab07214530cdb980680a7b66739653"),
File("Binaries/Retail/ShaderFixes/ad5430d5a6fb45a0-ps.txt",12843,"60ffbf99430f663f554d408da16abf7a30afbb5f50f6b4918bc78489f24d8d77"),
File("Binaries/Retail/ShaderFixes/b3be1d5576c12884-ps_replace.bin",1604,"4b928a638c6ce22fdc027d2edc85fa1d158b918fd7e3942fcc1373cf19353343"),
File("Binaries/Retail/ShaderFixes/c0a60932277e1437-ps.txt",15795,"a7b6d306eec548d5440fbcb3c7e2aed8178fb33035fc73c02f193f440a5db298"),
File("Binaries/Retail/ShaderFixes/cd527c501c9cb102-ps.txt",10805,"9ff25d4460fbadd2174aaed4345013e5da921178dc83f3a314b7617052920fdf"),
File("Binaries/Retail/ShaderFixes/cdd03b04b4e9606f-ps_replace.bin",17968,"cae20027f9ba447bac6f13e263fd0ca2904c3338f32edcb86c0e5f202666da18"),
File("Binaries/Retail/ShaderFixes/cf3d2c79fe5d62d7-ps_replace.bin",1604,"fd2c08c4f128d17f7d9243c94ab251f639cc1747a1f8666fa04ce9142465bed1"),
File("Binaries/Retail/ShaderFixes/d0e326f3076405fe-ps_replace.bin",17360,"27d27670a018fc92501f6f048cae2c673cdac58ff14c45949154732031b443a9"),
File("Binaries/Retail/ShaderFixes/d22409802ae4bc56-ps_replace.bin",1672,"c248a284ead44ec396201af78864d2b845c33db6528ed5b27d818b74797b1123"),
File("Binaries/Retail/ShaderFixes/d3b078597d870c3b-ps.txt",12950,"23b3b1ecb493b5562cd8bf366dc9bc5be3da67e54291f4a0e45d21a8f4bf9d0c"),
File("Binaries/Retail/ShaderFixes/d6f8788a6890b0fe-ps_replace.bin",1604,"4e2b61dfc2048c5ec33c68d9c64457b724d8a250671cd72637fc7d17ab1b5de7"),
File("Binaries/Retail/ShaderFixes/e2317b70ed545278-ps_replace.bin",17176,"58f7b8ad37d81c606d878824bab7cf2ac433a1212db9834817dd958bcc657e29"),
File("Binaries/Retail/ShaderFixes/e41dde56bcf1976f-ps_replace.bin",1188,"618a3e60cc7d762cba739f43a909949c4c13238f647849f246d1c500653a4fce"),
File("Binaries/Retail/ShaderFixes/e78fca4b469d4d35-ps_replace.bin",1672,"39ac2d8afa04656761d37a5106317927c79e8eebda3bed1ffeb126f8858e3413"),
File("Binaries/Retail/ShaderFixes/e81bd47db78bb0d3-ps.txt",13723,"88eb263814e340ec1618bcd3320df2785474954fd4dcbf296eb81268b7f40be0"),
File("Binaries/Retail/ShaderFixes/ee1873d6d7fc3c64-ps.txt",11188,"428dd040769636a3383f2978976cbfac188a21ebeff7b9ed6e05c50a074f8563"),
File("Binaries/Retail/ShaderFixes/ef3e8f37d6b9e536-ps_replace.bin",17392,"bacbbab03ef9db3a31f9f2ef0e2b104d67028a144afe4e0c81fac737e4986354"),
File("Binaries/Retail/ShaderFixes/f04841dfbd287e31-ps.txt",10641,"feebb97c6197562511d9b0da3901123b49de24ee067ebb1baf97183951663d80"),
File("Binaries/Retail/ShaderFixes/f764b08026cf925c-ps_replace.bin",27144,"66b20f8d7d628ba1cc94297d174565362c8862f6c1d41b6d69bfdf41a8293baf"),
File("Binaries/Retail/ShaderFixes/fb334c64ec98d294-ps.txt",14025,"7aebd1cee0dd4221c9061e094a17e719df1e25529124634a2dba345b7d59186a"),
File("Binaries/Retail/ShaderFixes/wave_cb0_tint.hlsl",522,"ea675aebb8e7dd868e44e88be672e8cca0f2aa36cd2d407feb9f4eabb665879b"),
File("Binaries/Retail/ShaderFixes/wave_tex_tint.hlsl",910,"cf77a65875aae0b5471d02ef7da4c290c1353690cecd2a1d4def7a5662fd9490"),
];
#[rustfmt::skip]
const GOLD:&[File]=&[
File("Binaries/Retail/ShaderFixes/024db616a8e69561-ps.txt",47088,"706cfa2eacaed65939344b8035704c8a75fab7945a0aae700608ab10f4fa34b8"),
File("Binaries/Retail/ShaderFixes/0b1843660c560ff3-ps.txt",33653,"084bcd1217885f249433fb97ec14065d411b23bbf166a3f5d9225bfba64c2e20"),
File("Binaries/Retail/ShaderFixes/12a22b6a70991474-ps_replace.bin",17824,"4cd3e41057d159bb407c11d3c24b66270600bd3c4b4e13ec63b420fc099be1a1"),
File("Binaries/Retail/ShaderFixes/1692e5a9651437fc-ps_replace.bin",1360,"24f54dbf989972199cb12b1f5fe3292d46effe171098ed2d77c0e0caba827aba"),
File("Binaries/Retail/ShaderFixes/1db0afa02de0b97d-ps.txt",12346,"bdaed8c2e3ec41f72a3f5bdc8716da7d10d4126ef56408a583c39e663f6740bc"),
File("Binaries/Retail/ShaderFixes/21f128c3f870176e-ps_replace.bin",26840,"963fc99ea4640716c6a17853a37a98809c5e19a822374a37964d4f6e29c2e006"),
File("Binaries/Retail/ShaderFixes/21f381bb3eedf9d4-ps_replace.bin",1672,"b75fcbad1298ec17010c9951075ea9b579112781d56272a0114092577d9a1e2c"),
File("Binaries/Retail/ShaderFixes/2793d2cdbd2e9679-ps_replace.bin",1604,"dadeeb6b001ad86b872cf1a57daf5f0c4e9b571a8d96da135be288eecd02f6cb"),
File("Binaries/Retail/ShaderFixes/2d5dd61c144fbffe-ps.txt",16529,"40dc5125475b48896196f61167371f0368d1fc5b6e48cc33f302c7b54843e8b9"),
File("Binaries/Retail/ShaderFixes/2e4fd724289d72b6-ps.txt",10981,"bd41994f8ecc2153c68f5658746c436c7c6be46be709163826d8d1d93639b642"),
File("Binaries/Retail/ShaderFixes/2edd48f277ffbdf1-ps_replace.bin",1604,"f4a6587b1a81e54bf6b5dd9400744aac3544138da166374ec2d94993dae232b1"),
File("Binaries/Retail/ShaderFixes/3d24c6651249df6e-ps.txt",15487,"b18137a6a031cc0e46d831def3ba1bd6005dd8a1ac82fbeecb2ab5642c223609"),
File("Binaries/Retail/ShaderFixes/47ac354567d1ae60-ps_replace.bin",17056,"d14989f2e61d6eef85ee934f7876a39cfab04bfb09efddd250c86ca9d6ed8bd5"),
File("Binaries/Retail/ShaderFixes/4c9a88f74004cd67-ps_replace.bin",25772,"16665f3bd9d3ae6adf03457d6a48347b0e40a857bf482bd19e87f7d943756f83"),
File("Binaries/Retail/ShaderFixes/527bd611d7fd7bec-ps_replace.bin",1604,"1b8bc65a8694ac650a3ee416f9879def2c2d3a8b65b97526aae396c6113fa56a"),
File("Binaries/Retail/ShaderFixes/583f3e88e9093415-ps.txt",11837,"4b84a1148e00eab3d11612ec1276c3063734e0d86aa26ef22e1d3a550d83ae18"),
File("Binaries/Retail/ShaderFixes/618b6dbac430a114-ps_replace.bin",17592,"05f025b8d49951dba5747dd4712cd26a285ee2d5dd2ab47f1626d4edcf5562f5"),
File("Binaries/Retail/ShaderFixes/6395138dedfe855c-ps.txt",33760,"a41e61b4f733b948ae31652174c9c96a05d91e0e825b663516ffdc3e969a7c55"),
File("Binaries/Retail/ShaderFixes/6cdc194abdb9b0f7-ps.txt",11077,"dab8cc33698d925db4f6d2fb60e63d37ffcc5078063f432218333848b755916e"),
File("Binaries/Retail/ShaderFixes/6e66fc27f0b999a4-ps.txt",14055,"6e48ce7a14cb164cba23482a828556724d06da958a595169e0453fde03391eef"),
File("Binaries/Retail/ShaderFixes/710a3209710fdd0d-ps_replace.bin",27832,"48c3fb2e660afdc94901e8a724634c0b8f9b066f94be0304211635f04369bba6"),
File("Binaries/Retail/ShaderFixes/72438b15f59356bb-ps_replace.bin",1672,"998bbc547365d5fe673d025d98bcedce8d36607428d1a307ca884e39f42f9000"),
File("Binaries/Retail/ShaderFixes/780e4b5d701950a7-ps_replace.bin",28116,"f2d7856e318f7e961626bb25464efa12fd88e4d46ee4145410628548ef4c629d"),
File("Binaries/Retail/ShaderFixes/7849c71d596646a3-ps_replace.bin",1672,"36c44b0d1f4c4576422a86814f9df5e1c30666d6ec4d66d7a4a2d5a6a69171fe"),
File("Binaries/Retail/ShaderFixes/906f56a96a5a8233-ps_replace.bin",25448,"1081d82da84e5f6514bd242171bfa00d4176dfaf47bceb214753a593ec621c6e"),
File("Binaries/Retail/ShaderFixes/913214313c39b2c9-ps_replace.bin",18088,"9f80f6659df1647d0274093de587ade2d4bd969fa584547327b8a7b1ac861ee2"),
File("Binaries/Retail/ShaderFixes/9ad695c307b29a1a-ps.txt",10871,"351daad446089f8489d4bbf557bdd00f2863712d1da3e115e238c17e551a8a42"),
File("Binaries/Retail/ShaderFixes/9ca7ef33945f6688-ps.txt",47864,"1aca82b313a314e27bb350490bc2991e993ec83f597e252af04b033bc1b0daa1"),
File("Binaries/Retail/ShaderFixes/9fc01267b7e0d68b-ps.txt",12993,"5c5f7d2e87e8fd00cd8a53c5eacefeeac6730c1a52ec7ee6495fb9588c45652b"),
File("Binaries/Retail/ShaderFixes/a2e78d955d0c6233-ps_replace.bin",1672,"6c3eac8cfe38c0ba53938bc8ae9b30ee0f9acc733a5d82314b78e9a0aca50712"),
File("Binaries/Retail/ShaderFixes/a66dbd50c497bd78-ps.txt",14669,"61b8cf04c3d3de14c80587a550831846fa7b482e8756b1c7f317be136a3d4821"),
File("Binaries/Retail/ShaderFixes/ababb0f2ead57a58-ps.txt",13747,"5651cd9ba4501604f9d3ae1323115f63db2932d4cd2c325b52636a1cf1335b5a"),
File("Binaries/Retail/ShaderFixes/ad5430d5a6fb45a0-ps.txt",12855,"770bab4f035248f69b7949f3e3f45645df28b9821304bba7b320c0bef5073123"),
File("Binaries/Retail/ShaderFixes/b3be1d5576c12884-ps_replace.bin",1604,"7632762c465bf654225a17b4883572d6cd79aeeda8a69f2464f87d6be0474ccc"),
File("Binaries/Retail/ShaderFixes/c0a60932277e1437-ps.txt",15795,"6bce577b4ce78d5502ee5316a4a8de7010163351649e40f06f9b981b04c82249"),
File("Binaries/Retail/ShaderFixes/cd527c501c9cb102-ps.txt",10817,"ae853d083368075cd72fca97aa67cad1ed2efdf9a33a40f4ded9e210e7a88b6f"),
File("Binaries/Retail/ShaderFixes/cdd03b04b4e9606f-ps_replace.bin",17968,"656c0e4842e615587d818e840168ca18ca76e22ddf33a341f4956e63d38e5441"),
File("Binaries/Retail/ShaderFixes/cf3d2c79fe5d62d7-ps_replace.bin",1604,"1397216010e31c0fc88cbabdac9342f11b29ccb9e91932582931349158886da3"),
File("Binaries/Retail/ShaderFixes/d0e326f3076405fe-ps_replace.bin",17360,"025cc90e88fa098f8d5176eeb8c3041c5ed73df30fc314e1a6595f05e8b10edd"),
File("Binaries/Retail/ShaderFixes/d22409802ae4bc56-ps_replace.bin",1672,"2b512ecdb8d43ac67a49136e820284b0d2297563edd15d5a208591275c05b540"),
File("Binaries/Retail/ShaderFixes/d3b078597d870c3b-ps.txt",12962,"8d41cab5144702376befa507a8e30e67775c1a31974e3a31601f81d99371c08a"),
File("Binaries/Retail/ShaderFixes/d6f8788a6890b0fe-ps_replace.bin",1604,"755c7d3dfb2acf5a79a6bbde562a35f1edc8631911a8d5c4f54c4aa865dc61fe"),
File("Binaries/Retail/ShaderFixes/e2317b70ed545278-ps_replace.bin",17176,"4098011e1d27760c6e446af2e6fb4e6a183c40eca4f8ed36c8602e44a71d0bfe"),
File("Binaries/Retail/ShaderFixes/e41dde56bcf1976f-ps_replace.bin",1188,"ed2c73ee6018a98ee7e1088c5550659f01567b56c762aae539af6127a3e760c2"),
File("Binaries/Retail/ShaderFixes/e78fca4b469d4d35-ps_replace.bin",1672,"823aba35483c9286bd23616b9ba597a586bf2c7f6bfcaad2de543098746e3d98"),
File("Binaries/Retail/ShaderFixes/e81bd47db78bb0d3-ps.txt",13735,"03fe48ccd9d6d0779cae7bd22ef0247d4c9bdc64e341cdf96a5e6d2db53f691a"),
File("Binaries/Retail/ShaderFixes/ee1873d6d7fc3c64-ps.txt",11200,"7e663904926aa25ab5ceb5db3b43014be30d1c6d5971380c8befa0128259a80d"),
File("Binaries/Retail/ShaderFixes/ef3e8f37d6b9e536-ps_replace.bin",17392,"d990f54629f8da6c9dba919ffc55702eed10bf1a9eb999303dedeb353631b4b9"),
File("Binaries/Retail/ShaderFixes/f04841dfbd287e31-ps.txt",10641,"379439d992abb50cd5cf1365f6f4bc0bb215dc5c96427321959deb808c7194a7"),
File("Binaries/Retail/ShaderFixes/f764b08026cf925c-ps_replace.bin",27144,"ba7e099e4eedf64e6855896b953f959d7ddeb6c0ac9fb60e746e0ec4a1b361bd"),
File("Binaries/Retail/ShaderFixes/fb334c64ec98d294-ps.txt",14037,"dba0da00636a26fa6dd2bb201b21b052274fd2826cfc6cbd6775a5f2780c2fc3"),
File("Binaries/Retail/ShaderFixes/wave_cb0_tint.hlsl",522,"9bf73095ec9c34638333386268947a8daf3ffbaad4fc0efae44543a796bd8671"),
File("Binaries/Retail/ShaderFixes/wave_tex_tint.hlsl",957,"8a933b938e5e413d22f68b36316a498c4de2288c501f875322f3ab2a639451ed"),
];
fn known() -> Vec<Recipe> {
    let core = File(
        "Binaries/Retail/z_3dmigoto.asi",
        3339776,
        "c60e04548558403e9a2d64eff2fdab61a77d71cc57ae9bc03f71e499d64ad300",
    );
    let config = File(
        "Binaries/Retail/d3dx.ini",
        65031,
        "8282321323eccf29ea373e21f569cb048075a7e5037354e5b33bccc8bd9aa67d",
    );
    let mut red = Recipe::new(
        "raiden-red",
        "Raiden Red Lightning 1.2",
        Kind::Shader,
        &[core, config],
        None,
    );
    red.files.extend_from_slice(RED);
    let mut gold = Recipe::new(
        "raiden-gold",
        "Raiden Kintsugi • Gold Lightning",
        Kind::Shader,
        &[config],
        None,
    );
    gold.files.extend_from_slice(GOLD);
    gold.files.push(core);
    vec![
        Recipe::new(
            "frame-lab-1",
            "MKX Frame Lab 1.0",
            Kind::FrameLab,
            &[
                File(
                    "Binaries/Retail/MKXFrameLab.asi",
                    201216,
                    "4faf8d91416023a84d09c338d848075e350f6bab2876d119decc40032fedde91",
                ),
                File(
                    "Binaries/Retail/MKXFrameLab_core.dll",
                    2245632,
                    "73bf0803b3b8840248712089874f8cd89289cb72e7398d24d620a72611352c0d",
                ),
                FRAME_INI,
            ],
            None,
        ),
        Recipe::new(
            "frame-lab-replay",
            "MKX Frame Lab Replay 1.0",
            Kind::FrameLab,
            &[
                File(
                    "Binaries/Retail/MKXFrameLab.asi",
                    201216,
                    "4faf8d91416023a84d09c338d848075e350f6bab2876d119decc40032fedde91",
                ),
                File(
                    "Binaries/Retail/MKXFrameLab_core.dll",
                    1352192,
                    "8402a2675f894e4973f89dd23859f1382e0ff5582733b8e1d630dec56d6d8497",
                ),
                FRAME_INI,
            ],
            None,
        ),
        Recipe::new(
            "mkxhook",
            "MKXHook",
            Kind::Hook,
            &[
                File(
                    "Binaries/Retail/MKXHook.asi",
                    538112,
                    "9d9e0e069bfd9fb4774e2ca56f4a4b7d85ebd6f7f56c3cf99134ac448094962e",
                ),
                File(
                    "Binaries/Retail/MKXHook.ini",
                    1417,
                    "24420192ff6b7137a9c7cd909661b91dbf70fffa2a4d8701a93ddbdf7d239aef",
                ),
            ],
            Some(File(
                "Binaries/Retail/dinput8.dll",
                236544,
                "d47f9bab7cb4897dc6457905ee2f4fa25d1f675684451eb6e0da7807ae3bb418",
            )),
        ),
        Recipe::new(
            "mkxhook-60",
            "MKXHook 60 FPS",
            Kind::Hook60,
            &[File(
                "Binaries/Retail/MKXHook.asi",
                47616,
                "757dc43dbfbca97f50771f74003f5416e04ebc3db16076c42d1c2348d7433ff6",
            )],
            Some(File(
                "Binaries/Retail/dinput8.dll",
                272896,
                "a494b8200179f3fd5b089c5ce24f42cac7400ea390f062fbdc4d779321585792",
            )),
        ),
        red,
        gold,
        Recipe::new(
            "raiden-b-3d",
            "Raiden B • Storm Eyes v2 • 3D",
            Kind::Skin,
            &[COSTUMES[0]],
            None,
        ),
        Recipe::new(
            "raiden-b-texture",
            "Raiden B • Storm Eyes v2 • Texture",
            Kind::Skin,
            &[COSTUMES[1]],
            None,
        ),
        Recipe::new(
            "raiden-c",
            "Raiden C • Kintsugi",
            Kind::Skin,
            &[COSTUMES[2]],
            None,
        ),
        Recipe::new(
            "reptile-n",
            "Reptile N • Deceptive",
            Kind::Skin,
            &[COSTUMES[3]],
            None,
        ),
        Recipe::new(
            "human-smoke",
            "Human Smoke • Triborg 1.0.3",
            Kind::Patch,
            &[File(
                "Asset/Char_Triborg_A.xxx",
                7852693,
                "b52d246225c3034f68d952ebac4ef1b01af391ece71f8e149d3a205c2c6dd121",
            )],
            None,
        ),
        Recipe::new(
            "bright-training",
            "Bright Training Stage 1.0",
            Kind::Patch,
            &[
                File(
                    "Asset/BGND_TrainingRoom.xxx",
                    17353,
                    "a225d652f9619b0462693712474cff9ea8acf93eb3ffe86910430ad97b6bcb9a",
                ),
                File(
                    "Asset/BGND_TrainingRoom_MapAssets.xxx",
                    7047278,
                    "e9f584e2a8386c15f5d335e8ecc7e31951219c0f6f71429f290e003f6ebb6821",
                ),
                File(
                    "Asset/BGND_TrainingRoom_ScriptAssets.xxx",
                    17992,
                    "21f13ec0dbea103fcc3433f1ea7387921a71695f5c88e5aa2356b2955a711cd6",
                ),
                File(
                    "Asset/ui_ps_ArenaSelect.xxx",
                    234787,
                    "7b782e28303dc637d75562121f83631d174104d52efd9352bec77b25250d5ad7",
                ),
            ],
            None,
        ),
    ]
}
