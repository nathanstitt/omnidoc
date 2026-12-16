//! Native driver for oracles/office.oracle.test.mjs.
use omnidoc_docx::{
    Block, Document, LineRule, ParaChild, Paragraph, ParagraphProps, Run, RunContent, Twips,
};
use std::error::Error;
use std::io::{self, Read};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().ok_or("expected text, spacing or resave")?;
    if mode == "resave" {
        let input = args.next().ok_or("expected input path")?;
        let output = args.next().ok_or("expected output path")?;
        Document::open(input)?.save(output)?;
        return Ok(());
    }
    let mut paragraph = Paragraph::default();
    match mode.as_str() {
        "text" => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text)?;
            paragraph.content.push(ParaChild::Run(Run {
                content: RunContent::Text(text),
                ..Run::default()
            }));
        }
        "spacing" => {
            let line_rule = match args.next().as_deref() {
                Some("Auto") => LineRule::Auto,
                Some("AtLeast") => LineRule::AtLeast,
                Some("Exact") => LineRule::Exact,
                _ => return Err("unknown line rule".into()),
            };
            let line = args.next().map(|v| v.parse().map(Twips)).transpose()?;
            paragraph.props = ParagraphProps {
                line_rule,
                line,
                ..Default::default()
            };
        }
        _ => return Err("unknown operation".into()),
    }
    let doc = Document {
        body: vec![Block::Paragraph(paragraph)],
        ..Default::default()
    };
    let reopened = Document::open_bytes(&doc.to_bytes()?)?;
    let [Block::Paragraph(p)] = reopened.body.as_slice() else {
        return Err("expected a paragraph".into());
    };
    if mode == "spacing" {
        print!("{:?}", p.props.line_rule);
        if let Some(Twips(line)) = p.props.line {
            print!(" {line}");
        }
    } else {
        let [ParaChild::Run(run)] = p.content.as_slice() else {
            return Err("expected a text run".into());
        };
        print!("{}", run.text());
    }
    Ok(())
}
