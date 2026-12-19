//! What par and budget each level's stored solution gives at today's prices.
//! usage: budgets
use overmatch_core::GameData;
use overmatch_core::attack::{Levels, price};

fn main() {
    let data = GameData::embedded();
    let Levels { rules, levels } = Levels::embedded(&data);
    for l in &levels {
        if l.closed.is_some() {
            continue;
        }
        let par: u32 = l
            .solution
            .iter()
            .map(|a| price(&data, data.shell(&a.shell).unwrap()))
            .sum();
        let budget = rules.budget(par, l.budget_floor(&data));
        println!("{} {} {} {} {}", l.id, l.par, par, l.budget, budget);
    }
}
