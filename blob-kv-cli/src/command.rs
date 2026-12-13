use chumsky::{prelude::*, text::ascii::keyword};

#[derive(Debug, PartialEq)]
pub enum Command {
    Get { key: String },
    Set { key: String, value: Option<String> },
    Del { key: String },
}

impl Command {
    pub fn from(str: &str) -> Result<Command, Vec<String>> {
        parser()
            .parse(str)
            .into_result()
            // TODO: improve error messages
            .map_err(|err| err.to_vec().iter().map(|e| e.to_string()).collect())
    }
}

fn parser<'src>() -> impl Parser<'src, &'src str, Command, extra::Err<Rich<'src, char>>> {
    let unquoted_value = any()
        .filter(|c: &char| !c.is_whitespace() && *c != '"' && *c != '\'')
        .repeated()
        .at_least(1)
        .to_slice()
        .map(str::to_string);
    let single_quoted_value = any()
        .filter(|c: &char| *c != '\'' && *c != '\n' && *c != '\r')
        .repeated()
        .to_slice()
        .map(str::to_string)
        .delimited_by(just('\''), just('\''));
    let double_quoted_value = any()
        .filter(|c: &char| *c != '"' && *c != '\n' && *c != '\r')
        .repeated()
        .to_slice()
        .map(str::to_string)
        .delimited_by(just('"'), just('"'));

    let value = choice((single_quoted_value, double_quoted_value, unquoted_value)).padded();

    let get = keyword("GET")
        .ignore_then(value)
        .map(|key| Command::Get { key });
    let set = keyword("SET")
        .ignore_then(value.then(value.or_not()))
        .map(|(key, value)| Command::Set { key, value });
    let del = keyword("DEL")
        .ignore_then(value)
        .map(|key| Command::Del { key });

    choice((get, set, del)).padded().then_ignore(end())
}

#[cfg(test)]
#[path = "command_test.rs"]
mod command_test;
