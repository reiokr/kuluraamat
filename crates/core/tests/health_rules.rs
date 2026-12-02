//! Tervise- ja korteriühistu vaikimisi reeglid.

use kuluraamat_core::classify::classify_statement;
use kuluraamat_core::parse::parse_statement_bytes;

const RAW: &str = "Kuupäev;Saaja/Maksja;Selgitus;Summa;Deebet/Kreedit\n\
01.11.2026;EEDENI KESKUSE APTEEK;apteek;10,21;D\n\
02.11.2026;Annelinna Sudameapteek;apteek;20,39;D\n\
03.11.2026;TARTU VTHK SA;visiit;4,50;D\n\
04.11.2026;Meliva Ulikool;visiit;5,00;D\n\
05.11.2026;TARTU LINN, SÕPRUSE PST 3 KÜ;november;321,98;D\n";

#[test]
fn health_and_korteriuhistu_rules() {
    let mut statement = parse_statement_bytes(RAW.as_bytes(), "rules.csv").unwrap();
    classify_statement(&mut statement, None, None, &["kruusement".to_string()]);

    let category = |name: &str| {
        statement
            .transactions
            .iter()
            .find(|tx| tx.counterparty == name)
            .and_then(|tx| tx.category.as_deref())
    };

    assert_eq!(
        category("EEDENI KESKUSE APTEEK"),
        Some("Ravimid ja ravikulud")
    );
    assert_eq!(
        category("Annelinna Sudameapteek"),
        Some("Ravimid ja ravikulud")
    );
    assert_eq!(category("TARTU VTHK SA"), Some("Ravimid ja ravikulud"));
    assert_eq!(category("Meliva Ulikool"), Some("Ravimid ja ravikulud"));
    assert_eq!(
        category("TARTU LINN, SÕPRUSE PST 3 KÜ"),
        Some("Korteriühistu")
    );
}
