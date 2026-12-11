use benzi_core::{
    db::repo::tags::TagNamespace as Ns,
    naming::{content_tags, dictionary_version, ip_key, parse, suggest, Origin},
};

#[test]
fn events_normalize_width_and_canonical_case() {
    for (input, expected) in [
        ("Ｃ１２", "C12"),
        ("c7", "C7"),
        ("C12345", "C12345"),
        ("comic1☆24", "COMIC1☆24"),
        ("コミティア150", "コミティア150"),
        ("例大祭", "例大祭"),
        ("例大祭21", "例大祭21"),
        ("紅楼夢", "紅楼夢"),
        ("紅楼夢20", "紅楼夢20"),
        ("サンクリ5", "サンクリ5"),
        ("こみトレ4", "こみトレ4"),
        ("エアコミケ", "エアコミケ"),
        ("エアコミケ3", "エアコミケ3"),
    ] {
        let result = parse(&format!("（{input}） ［架空筆名］ 試作便り"));
        assert_eq!(result.event.as_deref(), Some(expected));
        assert_eq!(result.authors, ["架空筆名"]);
        assert!(!result.tolerant);
    }
    for input in ["C", "C12x", "COMIC1☆", "コミティア", "サンクリ", "こみトレ"] {
        assert!(parse(&format!("({input}) [甲] 乙")).event.is_none());
    }
}

#[test]
fn credits_title_and_leading_notes_are_separate() {
    let parsed = parse(
        "(看过) (QA Flag) 【星砂汉化组】 (行星翻譯) [沙丘社 (甲、乙, 丙 & 丁 × 戊、甲)] \
         浮标日记 (试验星图)",
    );
    assert_eq!(parsed.personal.as_deref(), Some("看过"));
    assert_eq!(parsed.unknown, ["QA Flag"]);
    assert_eq!(parsed.groups, ["星砂汉化组", "行星翻譯"]);
    assert_eq!(parsed.languages, ["中文"]);
    assert_eq!(parsed.circle.as_deref(), Some("沙丘社"));
    assert_eq!(parsed.authors, ["甲", "乙", "丙", "丁", "戊"]);
    assert_eq!(parsed.title, "浮标日记");
    assert_eq!(parsed.parody.as_deref(), Some("试验星图"));
    assert!(!parsed.tolerant);

    let single = parse("[标本笔名] 浮标日记");
    assert_eq!(single.authors, ["标本笔名"]);
    assert!(single.circle.is_none());
    assert!(single.languages.is_empty());
    assert!(!single.tolerant);
    assert_eq!(parse("(みほん) 标题").personal.as_deref(), Some("みほん"));
    assert_eq!(
        parse("(这些内容超过六字) 标题").unknown,
        ["这些内容超过六字"]
    );
}

#[test]
fn credits_keep_nested_parentheses_inside_the_author_name() {
    let parsed = parse("[圈甲 (支部) (作者乙 (别名) & 作者丁)] 标题丙");
    assert_eq!(parsed.circle.as_deref(), Some("圈甲 (支部)"));
    assert_eq!(parsed.authors, ["作者乙 (别名)", "作者丁"]);
    assert_eq!(parsed.title, "标题丙");
    assert!(!parsed.tolerant);

    let compact = parse("[圈甲(作者乙 (别名))] 标题丙");
    assert_eq!(compact.circle.as_deref(), Some("圈甲"));
    assert_eq!(compact.authors, ["作者乙 (别名)"]);
    assert!(compact.tolerant);
}

#[test]
fn strips_archive_extensions_once_without_marking_tolerant() {
    let stem = "[架空笔名] 星砂模型 [中国翻訳]";
    let expected = parse(stem);
    assert!(!expected.tolerant);
    for extension in [".zip", ".CbZ", ".RAR", ".7Z", "．ＺＩＰ"] {
        assert_eq!(parse(&format!("{stem}{extension}")), expected);
    }
    assert_eq!(parse(".Zip"), Default::default());
    assert_eq!(parse("模型.zip.zip").title, "模型.zip");
    assert_eq!(parse("模型.zip 草稿").title, "模型.zip 草稿");
    assert_eq!(parse("模型.pdf").title, "模型.pdf");
    assert_eq!(parse("[甲] 乙 [ＱＡ．ＺＩＰ").unknown, ["ＱＡ"]);
}

#[test]
fn takes_multiple_leading_groups_then_event_and_credit() {
    let parsed = parse("[星砂汉化组] (天球重嵌) 【远星翻訳】 (c108) [测绘社 (模型君)] 云图 [DL版]");
    assert_eq!(parsed.event.as_deref(), Some("C108"));
    assert_eq!(parsed.groups, ["星砂汉化组", "天球重嵌", "远星翻訳"]);
    assert_eq!(parsed.circle.as_deref(), Some("测绘社"));
    assert_eq!(parsed.authors, ["模型君"]);
    assert_eq!(parsed.title, "云图");
    assert_eq!(parsed.languages, ["中文"]);
    assert_eq!(parsed.attributes, ["DL版"]);
    assert!(parsed.unknown.is_empty());
    assert!(!parsed.tolerant);
}

#[test]
fn numeric_and_date_credits_are_preserved_as_unknown() {
    for credit in [
        "２０２４．０７",
        "202501",
        "01",
        "2024-7-2",
        "2024/07/02",
        "2024年7月2日",
    ] {
        let parsed = parse(&format!("[{credit}] 云图 [無修正]"));
        assert!(parsed.authors.is_empty());
        assert!(parsed.circle.is_none());
        assert_eq!(parsed.unknown, [credit]);
        assert_eq!(parsed.title, "云图");
        assert_eq!(parsed.attributes, ["无修正"]);
        assert!(!parsed.tolerant);
    }
    assert_eq!(parse("[画师07] 云图").authors, ["画师07"]);
    assert_eq!(parse("[测绘社 (01)] 云图").authors, ["01"]);

    let parsed = parse("[测绘社 (&、)] 云图");
    assert!(parsed.circle.is_none());
    assert!(parsed.authors.is_empty());
    assert_eq!(parsed.unknown, ["测绘社 (&、)"]);
}

#[test]
fn title_keeps_internal_brackets_and_both_languages() {
    let parsed =
        parse("[模型君] 星砂(注记)航行 [新版]｜Voyage (试验原作) [星砂の繁体翻訳] [天球重嵌]");
    assert_eq!(parsed.title, "星砂(注记)航行 [新版]|Voyage");
    assert_eq!(parsed.parody.as_deref(), Some("试验原作"));
    assert_eq!(parsed.groups, ["星砂の繁体翻訳", "天球重嵌"]);
    assert!(parsed.unknown.is_empty());
    assert!(!parsed.tolerant);
    assert!(parse("[模型君] 星砂(注记]航行").tolerant);

    let suggestions = suggest("[模型君] 星砂(エルフ)航行｜Voyage (试验原作)");
    assert!(suggestions.iter().any(|item| item.namespace == Ns::Content
        && item.name == "精灵"
        && item.confidence == 0.7));
}

#[test]
fn balanced_nested_brackets_in_titles_do_not_trigger_tolerance() {
    for title in ["星砂(注[记])航行", "星砂[注【外(内)】记]航行"] {
        let parsed = parse(&format!("[甲] {title} [English]"));
        assert_eq!(parsed.title, title);
        assert_eq!(parsed.authors, ["甲"]);
        assert_eq!(parsed.languages, ["英文"]);
        assert!(parsed.unknown.is_empty());
        assert!(!parsed.tolerant);
    }
    assert!(parse("[甲] 星砂(注[记)航行 [English]").tolerant);
}

#[test]
fn trailing_round_segments_recognize_metadata_before_parody() {
    let parsed = parse("标题 (原作) (加笔12P) (某某个人汉化)");
    assert_eq!(parsed.parody.as_deref(), Some("原作"));
    assert_eq!(parsed.unknown, ["加笔12P"]);
    assert_eq!(parsed.groups, ["某某个人汉化"]);
    assert_eq!(parsed.languages, ["中文"]);
    assert!(!parsed.tolerant);

    let parsed =
        parse("[甲] 星砂 （English） (Digital) (COMIC 星砂 12号) (试验原作) (官中) (附注)");
    assert_eq!(parsed.languages, ["英文", "中文"]);
    assert_eq!(parsed.attributes, ["DL版"]);
    assert_eq!(parsed.magazine.as_deref(), Some("COMIC 星砂"));
    assert_eq!(parsed.parody.as_deref(), Some("试验原作"));
    assert_eq!(parsed.unknown, ["附注"]);
}

#[test]
fn machine_translation_segments_add_an_attribute_and_optional_group() {
    let parsed = parse("标题（ai渣翻）");
    assert_eq!(parsed.attributes, ["机翻"]);
    assert!(parsed.groups.is_empty());
    assert!(parsed.languages.is_empty());
    assert!(parsed.parody.is_none());
    // 和其他贴着正文的尾注一样，贴着标题的圆括号仍缺少空格。
    assert!(parsed.tolerant);

    let parsed = parse("【星砂渣翻】 [甲] 航行 [某某機翻] (浮标 AI 机翻) 【渣翻】");
    assert_eq!(parsed.authors, ["甲"]);
    assert_eq!(parsed.groups, ["星砂渣翻", "某某機翻", "浮标 AI 机翻"]);
    assert_eq!(parsed.attributes, ["机翻"]);
    assert_eq!(parsed.languages, ["中文"]);
    assert!(parsed.parody.is_none());
    assert!(parsed.unknown.is_empty());
    assert!(!parsed.tolerant);
}

#[test]
fn title_parts_keep_their_brackets_and_stop_at_other_metadata() {
    let parsed = parse("[甲] 星砂航行【前編】 [第12话] ［後篇］ (原作) [English] [下]");
    assert_eq!(parsed.title, "星砂航行【前編】 [第12话] ［後篇］");
    assert_eq!(parsed.parody.as_deref(), Some("原作"));
    assert_eq!(parsed.languages, ["英文"]);
    assert_eq!(parsed.unknown, ["下"]);
    assert!(!parsed.tolerant);

    let parsed = parse("[甲] 星砂航行 [第話] 【第A话】");
    assert_eq!(parsed.title, "星砂航行");
    assert_eq!(parsed.unknown, ["第話", "第A话"]);
}

#[test]
fn only_unrecognized_intervening_metadata_triggers_fallback() {
    let clean = "[模型君] [English] (Digital) 【样板重嵌】 星砂航行";
    let parsed = parse(clean);
    assert_eq!(parsed.title, "星砂航行");
    assert_eq!(parsed.languages, ["英文"]);
    assert_eq!(parsed.attributes, ["DL版"]);
    assert_eq!(parsed.groups, ["样板重嵌"]);
    assert!(parsed.unknown.is_empty());
    assert!(!parsed.tolerant);
    assert!(suggest(clean)
        .iter()
        .any(|item| item.namespace == Ns::Author && item.confidence == 0.8));

    let unknown = parse("[模型君] (附注) [English] 星砂航行");
    assert_eq!(unknown.title, parsed.title);
    assert_eq!(unknown.languages, ["英文"]);
    assert_eq!(unknown.unknown, ["附注"]);
    assert!(unknown.tolerant);
}

#[test]
fn suffixes_match_language_then_attribute_then_group() {
    let parsed = parse(
        "[合成笔名] 测试刊物 [汉化] 【Ｅｎｇｌｉｓｈ】 [日本語] [韓国翻訳] \
         [買動漫授權中文版] [無修正] 【Digital】 [フルカラー版] [AI Generated] [機翻] \
         [Ongoing] [试验原作·浮标汉化组] [  ＱＡ  ] 【尾部杂项】",
    );
    assert_eq!(parsed.languages, ["中文", "英文", "日文", "韩文"]);
    assert_eq!(
        parsed.attributes,
        ["无修正", "DL版", "全彩", "AI generated", "机翻", "连载中"]
    );
    assert_eq!(parsed.groups, ["试验原作·浮标汉化组"]);
    assert_eq!(parsed.unknown, ["  ＱＡ  ", "尾部杂项"]);
    assert_eq!(parse("[甲] 乙 [星砂汉化] [English]").languages, ["英文"]);
    assert_eq!(parse("试作裸标题 [中国翻译]").languages, ["中文"]);
    assert_eq!(parse("[甲] ⒜ 浮标日记").unknown, ["⒜"]);
}

#[test]
fn magazine_issue_numbers_are_removed() {
    for (input, expected) in [
        ("COMIC 虹色試験 2025年2月号", "COMIC 虹色試験"),
        ("コミック模型2月号", "コミック模型"),
        ("试作刊 第12号", "试作刊"),
        ("合成季刊 Ｖｏｌ．１２", "合成季刊"),
        ("COMIC 星砂 Vol. 12号", "COMIC 星砂"),
        ("COMIC 試験誌", "COMIC 試験誌"),
    ] {
        let parsed = parse(&format!("[甲] 乙 ({input}) (异星模型)"));
        assert_eq!(parsed.magazine.as_deref(), Some(expected));
        assert_eq!(parsed.parody.as_deref(), Some("异星模型"));
    }
}

#[test]
fn trailing_rounds_exclude_events_parts_notes_and_magazines_from_ip() {
    for event in [
        "C87",
        "こみトレ31",
        "サンクリ2018 Summer",
        "コミティア138",
        "エアコミケ3",
        "名華祭",
        "IDOL STAR FESTIV@L 4",
        "秋葉原超同人祭",
        "Cレヴォ12",
    ] {
        let parsed = parse(&format!("[甲] 合成标题 ({event}) (试验原作)"));
        assert_eq!(parsed.event.as_deref(), Some(event));
        assert_eq!(parsed.parody.as_deref(), Some("试验原作"));
        assert!(parsed.unknown.is_empty());
    }
    let parsed = parse("(C1) [甲] 合成标题 (C2)");
    assert_eq!(parsed.event.as_deref(), Some("C1"));
    assert!(parsed.parody.is_none());
    assert_eq!(parsed.unknown, ["C2"]);
    for part in ["1", "2-6", "7~8", "上", "後編", "第5话"] {
        let parsed = parse(&format!("[甲] 合成标题 （{part}） [完結編] (试验原作)"));
        assert_eq!(parsed.title, format!("合成标题 （{part}） [完結編]"));
        assert_eq!(parsed.parody.as_deref(), Some("试验原作"));
        assert!(parsed.unknown.is_empty());
        assert!(!parsed.tolerant);
    }
    for note in [
        "オリジナル",
        "オリ",
        "Original",
        "原创",
        "よろず",
        "Various",
        "別スキャン",
    ] {
        let parsed = parse(&format!("[甲] 合成标题 ({note}) (试验原作)"));
        assert_eq!(parsed.parody.as_deref(), Some("试验原作"));
        assert_eq!(parsed.unknown, [note]);
    }
    let parsed = parse("[甲] 合成标题 (Decensored) (WEEKLY合成刊 2025 No.41)");
    assert_eq!(parsed.attributes, ["无修正"]);
    assert_eq!(parsed.magazine.as_deref(), Some("WEEKLY合成刊"));
    assert!(parsed.parody.is_none());
    assert!(parsed.unknown.is_empty());
    let parsed = parse("（2-6） [甲] 合成标题");
    assert_eq!(parsed.title, "（2-6） 合成标题");
    assert_eq!(parsed.authors, ["甲"]);
    assert!(parsed.unknown.is_empty());
    assert_eq!(parse("(2-6)").unknown, ["2-6"]);
}

#[test]
fn filename_metadata_normalizes_language_attribute_and_escaped_ip() {
    let parsed = parse("[甲] 合成标题 (合成%3a星%2f月%3F) [官中] [AI生成]");
    assert_eq!(parsed.parody.as_deref(), Some("合成:星/月?"));
    assert_eq!(parsed.languages, ["中文"]);
    assert_eq!(parsed.attributes, ["AI generated"]);
    assert!(parse("合成标题 (官方中文)").attributes.is_empty());
    assert_eq!(parse("合成标题 (買動漫授權中文版)").languages, ["中文"]);
}

#[test]
fn builtin_ip_aliases_use_canonical_name_and_confidence() {
    for (alias, canonical) in [
        ("ブルーアーカイブ", "Blue Archive"),
        ("蔚蓝档案", "Blue Archive"),
        ("Blue_Archive", "Blue Archive"),
        ("Arknights：Endfield", "Arknights: Endfield"),
        ("Arknights%3A Endfield", "Arknights: Endfield"),
        ("Fate_Grand Order", "Fate/Grand Order"),
        ("FateGrand Order", "Fate/Grand Order"),
    ] {
        let suggestions = suggest(&format!("[甲] 合成标题 ({alias})"));
        let ip = suggestions
            .iter()
            .find(|item| item.namespace == Ns::Ip)
            .unwrap();
        assert_eq!((ip.name.as_str(), ip.confidence), (canonical, 0.8));
    }
    let suggestions = suggest("[甲] 合成标题 (ポケットモンスター サン・ムーン)");
    let ip = suggestions
        .iter()
        .find(|item| item.namespace == Ns::Ip)
        .unwrap();
    assert_eq!(
        (ip.name.as_str(), ip.confidence),
        ("ポケットモンスター サン・ムーン", 0.5)
    );
}

#[test]
fn recovers_credit_spacing_and_malformed_brackets() {
    for input in [
        "[圈甲(作者乙) ]标题丙",
        "[圈甲 (作者乙)]标题丙",
        "[圈甲(作者乙)] 标题丙",
        "[圈甲 (作者乙] 标题丙",
        "[圈甲 (作者乙) 标题丙 (原作丁) [English]",
    ] {
        let parsed = parse(input);
        assert_eq!(parsed.circle.as_deref(), Some("圈甲"), "{input}");
        assert_eq!(parsed.authors, ["作者乙"], "{input}");
        assert_eq!(parsed.title, "标题丙", "{input}");
        assert!(parsed.tolerant, "{input}");
    }
    let parsed = parse("[作者乙) 标题丙（原作丁");
    assert_eq!(parsed.authors, ["作者乙"]);
    assert_eq!(parsed.parody.as_deref(), Some("原作丁"));
    assert!(parsed.tolerant);
    assert!(parse("[作者乙] 标题丙(原作丁)").tolerant);
    assert!(!parse("［圈甲 （作者乙）］　标题丙").tolerant);

    let interrupted = parse("[作者乙] [English] (附注) 标题丙 (原作丁)");
    assert_eq!(interrupted.title, "标题丙");
    assert_eq!(interrupted.languages, ["英文"]);
    assert_eq!(interrupted.unknown, ["附注"]);
    assert_eq!(interrupted.parody.as_deref(), Some("原作丁"));
    assert!(interrupted.tolerant);
}

#[test]
fn degenerate_inputs_are_safe() {
    assert_eq!(parse(""), Default::default());
    let bracket_only = parse("()[]【】");
    assert!(bracket_only.title.is_empty());
    assert!(bracket_only.authors.is_empty());
    assert!(suggest("()[]【】").is_empty());
    assert!(parse("（［】").tolerant);
    assert!(parse(&"(".repeat(1000)).tolerant);
    let long = "极".repeat(1000);
    assert_eq!(parse(&long).title, long);
}

#[test]
fn content_tags_fold_kana_width_and_case_and_keep_best_alias() {
    for title in ["エルフの星", "えるふの星", "ｴﾙﾌの星", "ＤＡＲＫ ＥＬＦ!"]
    {
        assert_eq!(content_tags(title), vec![("精灵".into(), 0.7)]);
    }
    assert_eq!(content_tags("精灵"), vec![("精灵".into(), 0.4)]);
    assert_eq!(
        content_tags("精灵 エルフ dark elf"),
        vec![("精灵".into(), 0.7)]
    );
    assert_eq!(content_tags("妻の星"), vec![("人妻".into(), 0.4)]);
    assert_eq!(content_tags("ts"), vec![("性转".into(), 0.4)]);
    assert_eq!(content_tags("case: 3P."), vec![("多人".into(), 0.4)]);
    assert!(content_tags("self elves éelf elf2 elf_test X3P").is_empty());
    assert_eq!(content_tags("self, ELF!"), vec![("精灵".into(), 0.7)]);
    let generated = suggest("[メイド社 (エルフ、人妻)] 造船便笺 (女仆) [兔女郎翻譯]");
    assert!(generated.iter().all(|item| item.namespace != Ns::Content));
}

#[test]
fn lover_suggestion_requires_a_current_alias() {
    for (title, expected) in [
        ("彼女が作る紙の時計", false),
        ("恋人が作る紙の時計", true),
        ("彼氏が作る紙の時計", true),
    ] {
        let filename = format!("[合成作者] {title}");
        assert_eq!(parse(&filename).title, title);
        assert_eq!(
            suggest(&filename)
                .into_iter()
                .find(|item| item.namespace == Ns::Content && item.name == "恋人")
                .map(|item| item.origin),
            expected.then_some(Origin::Title),
            "{title}"
        );
    }
}

#[test]
fn suggestions_follow_every_confidence_rule_and_discount_tolerant_parse() {
    let standard = "(C19) (阅毕) 【星砂翻譯】 [环形社 (尺木)] エルフと天使 \
                    (星轨模型) (COMIC 试作社 第2号) [English] [Digital] [未知内容]";
    let expected = [
        (Ns::Source, "C19", 0.9, Origin::Filename),
        (Ns::Circle, "环形社", 0.8, Origin::Filename),
        (Ns::Author, "尺木", 0.8, Origin::Filename),
        (Ns::Ip, "星轨模型", 0.5, Origin::Filename),
        (Ns::Source, "COMIC 试作社", 0.7, Origin::Filename),
        (Ns::Language, "英文", 0.9, Origin::Filename),
        (Ns::Group, "星砂翻譯", 0.7, Origin::Filename),
        (Ns::Attribute, "DL版", 0.9, Origin::Filename),
        (Ns::Personal, "阅毕", 0.5, Origin::Filename),
        (Ns::Content, "精灵", 0.7, Origin::Title),
        (Ns::Content, "天使", 0.4, Origin::Title),
    ];
    let tolerant = standard.replace("环形社 (", "环形社(");
    assert!(!parse(standard).tolerant);
    assert!(parse(&tolerant).tolerant);
    for (input, factor) in [(standard, 1.0), (&tolerant, 0.6)] {
        let actual = suggest(input);
        assert_eq!(actual.len(), expected.len());
        for (item, (namespace, name, confidence, origin)) in actual.into_iter().zip(expected) {
            assert_eq!(
                (item.namespace, item.name.as_str(), item.origin),
                (namespace, name, origin)
            );
            assert!((item.confidence - confidence * factor).abs() < f32::EPSILON);
        }
    }
    let implied = suggest("[甲] 乙 [星砂翻譯]");
    assert!(implied.iter().any(|item| item.namespace == Ns::Language
        && item.name == "中文"
        && item.confidence == 0.9
        && item.origin == Origin::Filename));
    assert_eq!(Origin::Filename.as_str(), "filename");
    assert_eq!(Origin::Title.as_str(), "title");
}

#[test]
fn compares_normalized_ip_names_and_exports_dictionary_version() {
    for name in [
        "Fate_Grand Order",
        "FateGrand Order",
        "Fate Grand Order",
        "Ｆａｔｅ－Ｇｒａｎｄ・Ｏｒｄｅｒ",
    ] {
        assert_eq!(ip_key(name), "fategrandorder");
    }
    assert!(dictionary_version() >= 5);
}

#[test]
#[ignore = "在 Release 模式下验证解析性能"]
fn parses_ten_thousand_names_under_50_microseconds_each() {
    use std::{hint::black_box, time::Instant};

    let names: Vec<_> = (0..10_000)
        .map(|index| match index % 5 {
            0 => format!("(C12) [静水社 (蒲草、青沙)] 标本 {index} (测绘星图) [English] [Digital]"),
            1 => format!("（看过） 【样板汉化组】 ［远航社 （雨燕）］　模型日志 {index}"),
            2 => format!("[枕木] 站台 {index} (COMIC 试验刊 2025年2月号) [韩文]"),
            3 => format!("[山林社(栗果) ]记录 {index} [  ＱＡ  ]"),
            _ => format!("[云杉社 (松叶] 种植随记 {index} [日本語]"),
        })
        .collect();
    black_box(parse(&names[0]));
    for _ in 0..5 {
        let start = Instant::now();
        for name in &names {
            black_box(parse(black_box(name)));
        }
        let per_name_us = start.elapsed().as_secs_f64() * 1_000_000.0 / names.len() as f64;
        println!("{per_name_us:.4}");
        assert!(per_name_us < 50.0);
    }
}
