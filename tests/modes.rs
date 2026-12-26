//! Every site rule, the cost tuning, and the nested and separate modes on synthetic photos: what
//! is written reads back with the right password and with no other.
#![cfg(feature = "jpeg")]
#![allow(
    clippy::unwrap_used,
    reason = "the helpers fail the test on a broken fixture"
)]

#[path = "support/photos.rs"]
mod photos;

use photos::{TestRandom, half_flat, optimized, password, photo};
use stego_core::{
    Addition, Content, CostModel, Cover, Mode, Password, Place, Reading, Secret, SetError,
    Settings, SiteRule, StegoError, Tuning, extend, fit, hide, reveal, reveal_behind,
};

fn text(reading: Reading) -> Option<String> {
    match reading {
        Reading::Complete(found) => Some(found.content().as_text().unwrap().to_owned()),
        _ => None,
    }
}

/// Hides `secret` (and `decoy`) in `cover` under `settings` and returns the new photo.
fn write(
    cover: &Cover,
    settings: &Settings,
    secret: (&str, &Password),
    decoy: Option<(&str, &Password)>,
) -> Result<Cover, StegoError> {
    let secret_content = Content::text(secret.0).unwrap();
    let decoy_content = decoy.map(|(t, _)| Content::text(t).unwrap());
    let result = hide(
        &[cover],
        settings,
        Secret {
            content: &secret_content,
            password: secret.1,
        },
        decoy.zip(decoy_content.as_ref()).map(|((_, p), c)| Secret {
            content: c,
            password: p,
        }),
        &mut TestRandom(7),
    )?;
    Ok(Cover::new(result.files()[0].clone()).unwrap())
}

#[test]
fn every_site_rule_writes_a_standard_record_that_reads_back() {
    let cover = photo(320, 240, 1);
    let key = password("rule test password");
    for rule in SiteRule::ALL {
        let settings = Settings {
            site_rule: rule,
            ..Settings::default()
        };
        let new = write(&cover, &settings, (rule.name(), &key), None).unwrap();
        let Reading::Complete(found) = reveal(&[&new], &key).unwrap() else {
            panic!("{} did not read back", rule.name());
        };
        assert_eq!(found.content().as_text(), Some(rule.name()));
        assert_eq!(found.report().files[0].2.site_rule, rule);
    }
}

#[test]
fn a_tuned_record_reads_back_and_sigma_is_for_j_uniward_only() {
    let cover = photo(320, 240, 2);
    let key = password("tuning test password");
    for (rule, spec) in [
        (SiteRule::Full, "mul0=4,loop=4"),
        (SiteRule::Grow1, "comp=2,loop=8,sigma=-8"),
        (SiteRule::Ones10, "mul12=1.5,mul21=0.5"),
    ] {
        let settings = Settings {
            site_rule: rule,
            tuning: Tuning::parse(spec).unwrap(),
            ..Settings::default()
        };
        let new = write(&cover, &settings, (spec, &key), None).unwrap();
        assert_eq!(text(reveal(&[&new], &key).unwrap()).as_deref(), Some(spec));
    }
    let settings = Settings {
        cost_model: CostModel::Uerd,
        tuning: Tuning::parse("sigma=-8").unwrap(),
        ..Settings::default()
    };
    assert_eq!(
        write(&cover, &settings, ("x", &key), None).err(),
        Some(StegoError::Tuning)
    );
}

#[test]
fn a_photo_with_its_own_huffman_table_refuses_only_the_rules_that_move_zeros() {
    let cover = optimized(320, 240, 3);
    let key = password("huffman test password");
    let full = Settings {
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    assert_eq!(
        write(&cover, &full, ("x", &key), None).err(),
        Some(StegoError::HuffmanTable)
    );
    let new = write(&cover, &Settings::default(), ("kept tables", &key), None).unwrap();
    assert_eq!(
        text(reveal(&[&new], &key).unwrap()).as_deref(),
        Some("kept tables")
    );
}

#[test]
fn the_nested_secret_opens_only_inside_its_decoy() {
    let cover = photo(480, 352, 4);
    let (outer, inner) = (
        password("nested decoy password"),
        password("nested secret password"),
    );
    let decoy_text = "a shopping list, ".repeat(20);
    let settings = Settings {
        mode: Mode::Nested,
        ..Settings::default()
    };
    let new = write(
        &cover,
        &settings,
        ("the secret", &inner),
        Some((&decoy_text, &outer)),
    )
    .unwrap();
    assert_eq!(
        text(reveal(&[&new], &outer).unwrap()),
        Some(decoy_text.clone())
    );
    assert!(matches!(reveal(&[&new], &inner).unwrap(), Reading::Nothing));
    let found = reveal_behind(&[&new], &outer, &inner).unwrap();
    assert_eq!(text(found).as_deref(), Some("the secret"));
    // The wrong order opens nothing.
    assert!(matches!(
        reveal_behind(&[&new], &inner, &outer).unwrap(),
        Reading::Nothing
    ));
    // A lone message in the nested form reads as a standard one.
    let lone = write(&cover, &settings, (&decoy_text, &outer), None).unwrap();
    assert_eq!(text(reveal(&[&lone], &outer).unwrap()), Some(decoy_text));
}

#[test]
fn a_nested_secret_larger_than_the_padding_is_refused() {
    let cover = photo(480, 352, 5);
    let (outer, inner) = (
        password("nested decoy password"),
        password("nested secret password"),
    );
    let settings = Settings {
        mode: Mode::Nested,
        ..Settings::default()
    };
    let long_secret = "s".repeat(400);
    assert_eq!(
        write(
            &cover,
            &settings,
            (&long_secret, &inner),
            Some(("short decoy", &outer))
        )
        .err(),
        Some(StegoError::HiddenLong)
    );
}

#[test]
fn the_separate_secret_and_its_decoy_open_with_their_own_passwords() {
    let cover = photo(480, 352, 6);
    let (secret_key, decoy_key) = (
        password("separate secret password"),
        password("separate decoy password"),
    );
    for rule in [SiteRule::Frozen1, SiteRule::Full] {
        let settings = Settings {
            mode: Mode::Separate,
            site_rule: rule,
            ..Settings::default()
        };
        let new = write(
            &cover,
            &settings,
            ("secret part", &secret_key),
            Some(("decoy part", &decoy_key)),
        )
        .unwrap();
        assert_eq!(
            text(reveal(&[&new], &secret_key).unwrap()).as_deref(),
            Some("secret part")
        );
        assert_eq!(
            text(reveal(&[&new], &decoy_key).unwrap()).as_deref(),
            Some("decoy part")
        );
    }
}

#[test]
fn every_mode_takes_a_lone_message_and_only_the_standard_mode_refuses_a_second() {
    let cover = photo(800, 600, 9);
    let (key, other) = (
        password("the first password"),
        password("the second password"),
    );
    let (one, two) = (Content::text("a").unwrap(), Content::text("b").unwrap());
    for mode in Mode::ALL {
        let settings = Settings {
            mode,
            ..Settings::default()
        };
        assert!(fit(&[&cover], &settings, &one, None).is_ok(), "{mode:?}");
        assert!(
            write(&cover, &settings, ("a", &key), None).is_ok(),
            "{mode:?}"
        );
        // A decoy long enough that the secret behind it has room.
        let long = "an ordinary note ".repeat(20);
        let decoy = Content::text(&long).unwrap();
        let refused = (mode == Mode::Standard).then_some(StegoError::DecoyChoice);
        assert_eq!(
            fit(&[&cover], &settings, &two, Some(&decoy)).err(),
            refused,
            "{mode:?}"
        );
        let both = write(&cover, &settings, ("b", &key), Some((&long, &other)));
        assert_eq!(both.err(), refused, "{mode:?}");
    }
}

#[test]
fn a_standard_mode_takes_no_decoy_and_two_messages_need_two_passwords() {
    let cover = photo(320, 240, 8);
    let key = password("one password only");
    assert_eq!(
        write(
            &cover,
            &Settings::default(),
            ("a", &key),
            Some(("b", &password("another password")))
        )
        .err(),
        Some(StegoError::DecoyChoice)
    );
    let separate = Settings {
        mode: Mode::Separate,
        ..Settings::default()
    };
    assert_eq!(
        write(&cover, &separate, ("a", &key), Some(("b", &key))).err(),
        Some(StegoError::PasswordsEqual)
    );
}

#[test]
fn the_room_of_a_nested_secret_is_what_its_decoy_s_padding_takes() {
    let cover = photo(480, 352, 9);
    let (outer, inner) = (
        password("nested decoy password"),
        password("nested secret password"),
    );
    let settings = Settings {
        mode: Mode::Nested,
        ..Settings::default()
    };
    let decoy_text = "a shopping list, ".repeat(30);
    let decoy = Content::text(&decoy_text).unwrap();
    let room = fit(
        &[&cover],
        &settings,
        &Content::text("x").unwrap(),
        Some(&decoy),
    )
    .unwrap()
    .secret
    .maximum;
    assert!(room > 0);
    let fits = "s".repeat(room);
    let new = write(
        &cover,
        &settings,
        (&fits, &inner),
        Some((&decoy_text, &outer)),
    )
    .unwrap();
    assert_eq!(
        text(reveal_behind(&[&new], &outer, &inner).unwrap()),
        Some(fits)
    );
    let too_long = "s".repeat(room + 1);
    assert_eq!(
        write(
            &cover,
            &settings,
            (&too_long, &inner),
            Some((&decoy_text, &outer))
        )
        .err(),
        Some(StegoError::HiddenLong)
    );
}

#[test]
fn the_room_of_a_separate_secret_can_be_written() {
    let cover = photo(480, 352, 10);
    let (secret_key, decoy_key) = (
        password("separate secret password"),
        password("separate decoy password"),
    );
    let settings = Settings {
        mode: Mode::Separate,
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    let decoy_text = "decoy";
    let rooms = fit(
        &[&cover],
        &settings,
        &Content::text("x").unwrap(),
        Some(&Content::text(decoy_text).unwrap()),
    )
    .unwrap();
    let secret = "s".repeat(rooms.secret.maximum);
    let new = write(
        &cover,
        &settings,
        (&secret, &secret_key),
        Some((decoy_text, &decoy_key)),
    )
    .unwrap();
    assert_eq!(text(reveal(&[&new], &secret_key).unwrap()), Some(secret));
}

#[test]
fn the_room_refuses_a_rule_the_photo_s_tables_cannot_carry() {
    let cover = optimized(320, 240, 11);
    let full = Settings {
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    assert_eq!(
        fit(&[&cover], &full, &Content::text("x").unwrap(), None).err(),
        Some(StegoError::HuffmanTable)
    );
    let capacity = cover.capacity(&full);
    assert_eq!((capacity.max_bytes, capacity.recommended_bytes), (0, 0));
    assert!(cover.capacity(&Settings::default()).max_bytes > 0);
}

/// A set of three photos, any two of which give each message, in `mode`.
fn two_of_three(mode: Mode, secret: &Password, decoy: &Password) -> Vec<Cover> {
    let covers: Vec<Cover> = (0..3).map(|i| photo(480, 352, 40 + i)).collect();
    let refs: Vec<&Cover> = covers.iter().collect();
    let settings = Settings {
        mode,
        needed: Some(2),
        ..Settings::default()
    };
    let (secret_text, decoy_text) = (
        Content::text("s").unwrap(),
        Content::text(&"d".repeat(600)).unwrap(),
    );
    let result = hide(
        &refs,
        &settings,
        Secret {
            content: &secret_text,
            password: secret,
        },
        Some(Secret {
            content: &decoy_text,
            password: decoy,
        }),
        &mut TestRandom(41),
    )
    .unwrap();
    result
        .files()
        .iter()
        .map(|f| Cover::new(f.clone()).unwrap())
        .collect()
}

#[test]
fn the_secret_of_a_nested_or_separate_set_says_it_cannot_grow_in_either_order() {
    let (secret, decoy) = (
        password("set secret password"),
        password("set decoy password"),
    );
    let fresh = photo(480, 352, 50);
    for mode in [Mode::Separate, Mode::Nested] {
        let set = two_of_three(mode, &secret, &decoy);
        let photos: Vec<&Cover> = set.iter().collect();
        let mut orders = vec![(&decoy, Some(&secret))];
        if mode == Mode::Separate {
            // The separate secret opens with its own password alone.
            orders.push((&secret, None));
        }
        for (first, behind) in orders {
            let addition = Addition {
                photos: &photos,
                photo: &fresh,
                password: first,
                behind,
                place: Place::Next,
            };
            assert_eq!(
                extend(&addition, &Settings::default(), &mut TestRandom(51)).err(),
                Some(StegoError::Set(SetError::SecretCannotGrow)),
                "{mode:?}"
            );
        }
    }
}

#[test]
fn the_maximum_room_under_the_default_rule_can_be_written() {
    let cover = photo(320, 240, 12);
    let (key, decoy_key) = (
        password("maximum room password"),
        password("maximum decoy password"),
    );
    let probe = Content::text("x").unwrap();
    let most = fit(&[&cover], &Settings::default(), &probe, None)
        .unwrap()
        .secret
        .maximum;
    let message = "m".repeat(most);
    let new = write(&cover, &Settings::default(), (&message, &key), None).unwrap();
    assert_eq!(text(reveal(&[&new], &key).unwrap()), Some(message));
    // The separate secret's part holds about the movable sites expected of it; the room's margin
    // below the writers' limit covers the difference.
    let separate = Settings {
        mode: Mode::Separate,
        ..Settings::default()
    };
    let decoy = Content::text("decoy").unwrap();
    let most = fit(&[&cover], &separate, &probe, Some(&decoy))
        .unwrap()
        .secret
        .maximum;
    let secret = "s".repeat(most);
    let new = write(
        &cover,
        &separate,
        (&secret, &key),
        Some(("decoy", &decoy_key)),
    )
    .unwrap();
    assert_eq!(text(reveal(&[&new], &key).unwrap()), Some(secret));
}

#[test]
fn a_flat_area_that_a_model_prices_as_impossible_still_counts_and_writes() {
    let cover = half_flat(320, 240, 13);
    let key = password("flat area password");
    let settings = Settings {
        cost_model: CostModel::Uerd,
        site_rule: SiteRule::Full,
        ..Settings::default()
    };
    let most = fit(&[&cover], &settings, &Content::text("x").unwrap(), None)
        .unwrap()
        .secret
        .maximum;
    let message = "f".repeat(most);
    let new = write(&cover, &settings, (&message, &key), None).unwrap();
    assert_eq!(text(reveal(&[&new], &key).unwrap()), Some(message));
}

#[test]
fn a_set_of_unlike_photos_takes_the_room_fit_gives() {
    // A textured photo and one half flat: their shares of movable sites differ.
    let covers = [photo(320, 240, 14), half_flat(320, 240, 15)];
    let refs: Vec<&Cover> = covers.iter().collect();
    let key = password("set room password");
    let most = fit(
        &refs,
        &Settings::default(),
        &Content::text("x").unwrap(),
        None,
    )
    .unwrap()
    .secret
    .maximum;
    let message = "u".repeat(most);
    let content = Content::text(&message).unwrap();
    let result = hide(
        &refs,
        &Settings::default(),
        Secret {
            content: &content,
            password: &key,
        },
        None,
        &mut TestRandom(15),
    )
    .unwrap();
    let new: Vec<Cover> = result
        .files()
        .iter()
        .map(|f| Cover::new(f.clone()).unwrap())
        .collect();
    // Writing takes more than the room, so each record shows that fit kept its photo's room.
    for (cover, file) in covers.iter().zip(&result.report().files) {
        let sites = cover.capacity(&Settings::default()).sites;
        let bits = file.secret.record_bits;
        assert!(bits <= sites / 4, "{bits} bits over {sites} movable sites");
    }
    let refs: Vec<&Cover> = new.iter().collect();
    assert_eq!(text(reveal(&refs, &key).unwrap()), Some(message));
}

#[test]
fn the_separate_mode_refuses_a_record_its_part_of_the_photo_cannot_carry() {
    let cover = photo(320, 240, 21);
    let key = password("separate long secret password");
    let decoy_key = password("separate long decoy password");
    let separate = Settings {
        mode: Mode::Separate,
        ..Settings::default()
    };
    let long = "l".repeat(3 * cover.capacity(&separate).max_bytes);
    let refused = |secret: &str, decoy: &str| {
        write(&cover, &separate, (secret, &key), Some((decoy, &decoy_key)))
            .err()
            .unwrap()
    };
    assert_eq!(refused("s", &long), StegoError::MessageLong);
    assert_eq!(refused(&long, "d"), StegoError::MessageLong);
}
