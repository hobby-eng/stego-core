// Observations for the named snapshot. All photos and messages are synthetic.
use stego_core::algorithm::{model::Costs, stc};
use stego_core::research::{self, Plan};
use stego_core::{Content, CostModel, Cover, Length, Mode, Settings, Tuning, fit, inspect};

fn xmp(main: &[u8], attr: &str, map: bool) -> Vec<u8> {
    let other = if map {
        r#"<rdf:li><Container:Item Item:Mime="image/jpeg" Item:Semantic="GainMap" Item:Length="198062"/></rdf:li>"#
    } else {
        ""
    };
    let data = format!(
        r#"http://ns.adobe.com/xap/1.0/{}<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/"><Container:Directory><rdf:Seq><rdf:li><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary" {attr}/></rdf:li>{other}</rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        '\0'
    );
    [
        &main[..2],
        &[255, 225],
        &u16::try_from(data.len() + 2).unwrap().to_be_bytes(),
        data.as_bytes(),
        &main[2..],
    ]
    .concat()
}
fn main() {
    let main = std::fs::read(std::env::args().nth(2).unwrap()).unwrap();
    let msg = Content::text("x").unwrap();
    let primary = |n| xmp(&main, &format!("Item:Length=\"{n:010}\""), false);
    let padded = primary(primary(0).len());
    for (name, data) in [
        ("primary", xmp(&main, "", false)),
        ("gone", xmp(&main, "", true)),
        ("stale", xmp(&main, "Item:Length=\"1234\"", true)),
        ("padded", padded),
    ] {
        match Cover::new(data) {
            Ok(cover) => {
                for length in [Length::Plain, Length::Strict, Length::WhenNeeded] {
                    let config = Settings {
                        length,
                        ..Settings::default()
                    };
                    println!(
                        "{name} {length:?} {:?}",
                        fit(&[&cover], &config, &msg, None).map(|_| ())
                    );
                }
            }
            Err(reason) => println!("{name} admission {reason:?}"),
        }
    }
    for len in [64, 65, 66, 91] {
        let mut photo = main.clone();
        for name in ["aecDebug", "gatmDebug", "afDebug", "awbDebug"] {
            photo.extend(name.as_bytes());
            photo.push(len);
            photo.extend(vec![0; len as usize]);
        }
        println!(
            "pixel {len} {:?}",
            Cover::new(photo).map(|c| c.info().after_image)
        );
    }
    let flat = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    println!(
        "flat {:?} max {}",
        inspect(&flat).usable,
        Cover::new(flat)
            .unwrap()
            .capacity(&Settings::default())
            .max_bytes
    );
    let cover = Cover::new(main).unwrap();
    let settings = Settings {
        cost_model: CostModel::Uerd,
        tuning: Tuning::parse("sigma=-8").unwrap(),
        ..Settings::default()
    };
    println!(
        "tuning {:?} max {}",
        fit(&[&cover], &settings, &msg, None).map(|_| ()),
        cover.capacity(&settings).max_bytes
    );
    let mut plan = Plan {
        settings: Settings {
            needed: Some(2),
            ..Settings::default()
        },
        rate: 0.05,
        share: 0.,
        seed: 7,
    };
    println!(
        "threshold {:?}",
        research::write(&cover, &plan).map(|m| m.read_back)
    );
    plan.settings.needed = None;
    plan.settings.mode = Mode::Separate;
    plan.share = 0.5;
    match research::write(&cover, &plan) {
        Ok(m) => {
            let output = Cover::new(m.file).unwrap();
            println!(
                "separate {:?} complete {:?} omitted {:?}",
                m.decoy_bytes,
                research::read_back(&output, &plan, m.secret_bytes, m.decoy_bytes),
                research::read_back(&output, &plan, m.secret_bytes, None)
            );
        }
        Err(e) => println!("separate {e:?}"),
    }
    for h in [10, 16, 17] {
        let mut bits = [0; 17];
        bits[0] = 1;
        let cols = stc::columns(17, h, 7);
        let direct = stc::binary_extract(&bits, 17, &cols, h, 17);
        let prefix = stc::prefix_extract(&stc::column_prefix(&bits, &cols, h), 17, h, 17);
        println!(
            "height {h} equal {} last {} {}",
            direct == prefix,
            direct[16],
            prefix[16]
        );
    }
    let costs = Costs::new(vec![1e100], vec![f64::INFINITY]).unwrap();
    println!(
        "lambda {:?}",
        stc::solve_lambda(&costs, 0.5)
            .map(|v| (v, stc::change_probabilities(v, 1e100, f64::INFINITY)))
    );
    let prices = Costs::new(vec![1., 2.], vec![1., 1.5]).unwrap();
    println!(
        "ternary {:?}",
        stc::ternary_embed(&[0, 0], &prices, &[1, 0], 7, 1024).map(|t| t.stego)
    );
}
