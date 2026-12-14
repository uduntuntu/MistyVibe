#![cfg(target_os = "linux")]
mod corpus;
mod coverage;
mod model;
mod run;

use model::{Case, Result, read_json, write_json};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn adapter(argv: Vec<OsString>) -> Result<()> {
    let [target, out, campaign, family, abi, values @ ..] = argv.as_slice() else {
        return Err("adapter arguments".into());
    };
    let out = PathBuf::from(out);
    let target = PathBuf::from(target);
    let name = campaign.to_string_lossy();
    let family = family.to_string_lossy();
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err("unsafe campaign name".into());
    }
    let alloc = out.join("alloc");
    fs::create_dir_all(&alloc)?;
    // The external fuzzer runs sequentially. Exclusive directory creation also
    // protects against accidentally assigning the same case ID twice.
    let mut index = 0;
    let id = loop {
        let id = format!("{name}-{index:04}");
        match fs::create_dir(alloc.join(&id)) {
            Ok(()) => break id,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => index += 1,
            Err(e) => return Err(e.into()),
        }
    };
    let values: Vec<_> = values.iter().map(model::os_bytes).collect();
    let cases = corpus::from_fuzzer(&family, &id, &values)?;
    let mut ids = vec![];
    for c in cases {
        run::execute_case(&target, &out, &c, abi == "yes")?;
        ids.push(c.id);
    }
    // The *outer* fuzzer records this exact link to each measured execution.
    println!("{}", json!({"target_cases":ids}));
    Ok(())
}

fn campaign(
    fuzzer: &Path,
    target: &Path,
    out: &Path,
    input: &Path,
    name: &str,
    family: &str,
    abi: bool,
    limit: usize,
    seed: u64,
) -> Result<Vec<Case>> {
    let dir = out.join("campaigns").join(name);
    fs::create_dir_all(&dir)?;
    let data = fs::read(input)?;
    fs::write(dir.join("input.tsv"), &data)?;
    let mut cmd = Command::new(fuzzer);
    cmd.args([
        "-f",
        "fuzzer",
        "--seed",
        &seed.to_string(),
        "--cases",
        &limit.to_string(),
        "--timeout-ms",
        "30000",
        "--max-output-bytes",
        "65536",
        "--",
    ])
    .arg(env::current_exe()?)
    .arg("adapter")
    .arg(target)
    .arg(out)
    .arg(name)
    .arg(family)
    .arg(if abi { "yes" } else { "no" })
    .env_remove("LLVM_PROFILE_FILE");
    match family {
        "fuzzer" => {
            cmd.args(["%A%", "%B%"]);
        }
        "options" => {
            cmd.args(["%CASES%", "%TIMEOUT%", "%OUTPUT%", "%SEED%"]);
        }
        _ => {
            cmd.arg("%VALUE%");
        }
    }
    let execution = run::capture(
        &mut cmd,
        &dir,
        "external-fuzzer",
        &data,
        "file",
        Duration::from_secs((limit as u64) * 32 + 10),
    )?;
    if !execution.success() {
        return Err(format!(
            "external fuzzer {name}: {}",
            String::from_utf8_lossy(&execution.stderr)
        )
        .into());
    }
    let records = std::str::from_utf8(&execution.stdout)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if records.first().is_none_or(|v| v["type"] != "run")
        || records.last().is_none_or(|v| v["type"] != "end")
    {
        return Err("outer fuzzer did not emit complete campaign".into());
    }
    let mut cases: Vec<Case> = vec![];
    for v in records.iter().filter(|v| v["type"] == "case") {
        if v["exit_code"] != 0 || v["timed_out"] != false || v["stdout"]["truncated"] != false {
            return Err(format!("outer case failed: {v}").into());
        }
        let data = model::unbytes(&v["stdout"]["data"])?;
        let link: Value = serde_json::from_slice(&data)?;
        for id in link["target_cases"]
            .as_array()
            .ok_or("adapter lost case association")?
        {
            let id = id.as_str().ok_or("invalid case id")?;
            cases.push(read_json(&out.join("external").join(id).join("case.json"))?);
        }
    }
    if cases.len() != 2 * (records.len() - 2) {
        return Err("expected matched default/force executions".into());
    }
    write_json(
        &dir.join("case-links.json"),
        &cases.iter().map(|c| &c.id).collect::<Vec<_>>(),
    )?;
    Ok(cases)
}

fn prepare(out: &Path) -> Result<(PathBuf, bool)> {
    fs::create_dir_all(out.parent().ok_or("output parent")?)?;
    fs::create_dir(out)?;
    let out = out.canonicalize()?;
    fs::create_dir(out.join("external"))?;
    let probe = run::landlock();
    let abi = probe["available"].as_bool().unwrap_or(false);
    write_json(
        &out.join("environment.json"),
        &json!({"landlock":probe,"arch":env::consts::ARCH,"os":env::consts::OS}),
    )?;
    Ok((out, abi))
}

fn execute(repo: &Path, fuzzer: Option<&Path>, input: &Path, out: &Path) -> Result<i32> {
    let repo = repo.canonicalize()?;
    let (out, abi) = prepare(out)?;
    let build = coverage::build(&repo, &out)?;
    let mut all_cases = vec![];
    let mut measured = vec![];
    if let Some(fuzzer) = fuzzer {
        let fuzzer = fuzzer.canonicalize()?;
        if fuzzer == build.binary.canonicalize()? {
            return Err("the external fuzzer must not be the instrumented target".into());
        }
        write_json(
            &out.join("external-fuzzer.json"),
            &json!({"path":fuzzer,"target":build.binary}),
        )?;
        let initial = corpus::fixed();
        for case in &initial {
            run::execute_case(&build.binary, &out, case, abi)?;
        }
        coverage::measure_cases(&build, &out, &initial, &mut measured)?;
        all_cases.extend(initial);
        for family in ["direct", "inspect", "fuzzer"] {
            let cases = campaign(
                &fuzzer,
                &build.binary,
                &out,
                &input.join(format!("{family}.tsv")),
                &format!("outer-{family}"),
                family,
                abi,
                12,
                42,
            )?;
            coverage::measure_cases(&build, &out, &cases, &mut measured)?;
            all_cases.extend(cases);
        }
        // Coverage feedback chooses another *external MistyVibe* campaign.
        // No homemade mutators or replacement fuzz engine.
        let mut feedback = vec![];
        for (family, file) in [
            ("inspect", "src/helpers/inspect.rs"),
            ("fuzzer", "src/fuzzer/mutation.rs"),
        ] {
            if coverage::has_gap(&measured, file) {
                let name = format!("feedback-{family}");
                feedback.push(
                    json!({"campaign":name,"reason":format!("observed unhit regions in {file}")}),
                );
                let cases = campaign(
                    &fuzzer,
                    &build.binary,
                    &out,
                    &input.join(format!("{family}-feedback.tsv")),
                    &name,
                    family,
                    abi,
                    12,
                    91,
                )?;
                coverage::measure_cases(&build, &out, &cases, &mut measured)?;
                all_cases.extend(cases);
            }
        }
        if coverage::has_gap(&measured, "src/fuzzer/mod.rs") {
            feedback.push(json!({"campaign":"feedback-options","reason":"unhit fuzzer dispatch/config regions; vary numeric options without executing an inner target"}));
            let cases = campaign(
                &fuzzer,
                &build.binary,
                &out,
                &input.join("options-feedback.tsv"),
                "feedback-options",
                "options",
                abi,
                12,
                91,
            )?;
            coverage::measure_cases(&build, &out, &cases, &mut measured)?;
            all_cases.extend(cases);
            let cases = model::pair(
                "feedback-missing-value",
                "fuzzer.options.missing",
                model::args(&["fuzzer", "--seed"]),
                b"V\nx\n".to_vec(),
                "file",
                model::Oracle::Reject,
            );
            for case in &cases {
                run::execute_case(&build.binary, &out, case, abi)?;
            }
            coverage::measure_cases(&build, &out, &cases, &mut measured)?;
            all_cases.extend(cases);
        }
        if coverage::has_gap(&measured, "src/main.rs") {
            let cases=model::pair("feedback-self-signal","cli.self-signal",vec![],
                b"case \"$(cat /proc/$PPID/comm)\" in mistyvibe) kill -TERM \"$PPID\";; *) exit 99;; esac\n".to_vec(),
                "pipe",model::Oracle::SelfSignal);
            feedback.push(json!({"campaign":"feedback-self-signal","reason":"unhit main regions; target only its verified own parent to test signal translation"}));
            for c in &cases {
                run::execute_case(&build.binary, &out, c, abi)?;
            }
            coverage::measure_cases(&build, &out, &cases, &mut measured)?;
            all_cases.extend(cases);
        }
        write_json(&out.join("feedback.json"), &feedback)?;
    } else {
        all_cases = read_json(input)?;
        let mut ids = BTreeSet::new();
        if all_cases.iter().any(|c: &Case| !ids.insert(c.id.clone())) {
            return Err("duplicate case id in replay".into());
        }
        for c in &all_cases {
            run::execute_case(&build.binary, &out, c, abi)?;
        }
        coverage::measure_cases(&build, &out, &all_cases, &mut measured)?;
    }
    write_json(&out.join("corpus.json"), &all_cases)?;
    measured.extend(coverage::rust_tests(&build, &out, abi)?);
    coverage::summarize(&build, &out, &measured)?;
    let fail = measured.iter().any(|m| m.result["outcome"] == "fail");
    let incomplete = measured.iter().any(|m| {
        m.result["outcome"] == "blocked"
            || (m.coverage.completeness != "complete" && m.result["operation"] != "cli.self-signal")
    });
    Ok(if fail {
        1
    } else if incomplete {
        2
    } else {
        0
    })
}

fn compare(before: &Path, after: &Path, out: &Path) -> Result<i32> {
    let a: Vec<Case> = read_json(&before.join("corpus.json"))?;
    let b: Vec<Case> = read_json(&after.join("corpus.json"))?;
    if a != b {
        return Err("different frozen input corpora".into());
    }
    let same_env = fs::read(before.join("environment.json"))?
        == fs::read(after.join("environment.json"))?
        && fs::read(before.join("build/rustc.stdout"))?
            == fs::read(after.join("build/rustc.stdout"))?
        && fs::read(before.join("build/llvm-cov-version.stdout"))?
            == fs::read(after.join("build/llvm-cov-version.stdout"))?;
    let mut changes = vec![];
    for c in a {
        let d = before.join("external").join(&c.id);
        let e = after.join("external").join(&c.id);
        let mut changed = vec![];
        for n in [
            "actual.stdout",
            "actual.stderr",
            "actual.status.json",
            "actual-state.json",
            "result.json",
        ] {
            if fs::read(d.join(n))? != fs::read(e.join(n))? {
                changed.push(n);
            }
        }
        if !changed.is_empty() {
            changes.push(json!({"case":c.id,"changed":changed}));
        }
    }
    let score_index = |path: &Path| -> Result<BTreeMap<String, Vec<Value>>> {
        let rows: Vec<Value> = read_json(&path.join("function-scores.json"))?;
        let mut map: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for row in rows {
            let key = format!("{} {}", row["file"], row["label"]);
            map.entry(key).or_default().push(row);
        }
        Ok(map)
    };
    let a = score_index(before)?;
    let b = score_index(after)?;
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let mut functions = vec![];
    for k in keys {
        let left = a.get(k);
        let right = b.get(k);
        let delta = match (left, right) {
            (Some(l), Some(r)) if l.len() == 1 && r.len() == 1 => {
                l[0]["external"]["observed_calls"]
                    .as_i64()
                    .zip(r[0]["external"]["observed_calls"].as_i64())
                    .map(|(x, y)| y - x)
            }
            _ => None,
        };
        functions
            .push(json!({"definition":k,"before":left,"after":right,"observed_calls_delta":delta}));
    }
    write_json(
        out,
        &json!({"equivalent_environment":same_env,"functional_changes":changes,"function_comparison":functions,
        "note":"Unique file/label matching is heuristic. Observed counts may be incomplete; see per-function flags."}),
    )?;
    println!(
        "{} behavioural changes, comparable environment: {same_env}",
        changes.len()
    );
    Ok(if same_env && changes.is_empty() { 0 } else { 1 })
}

fn real_main() -> Result<i32> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice(){
        [mode,rest @ ..] if mode=="adapter"=>{adapter(rest.to_vec())?;Ok(0)}
        [mode,repo,fuzzer,inputs,out] if mode=="run"=>execute(Path::new(repo),Some(Path::new(fuzzer)),Path::new(inputs),Path::new(out)),
        [mode,repo,corpus,out] if mode=="replay"=>execute(Path::new(repo),None,Path::new(corpus),Path::new(out)),
        [mode,before,after,out] if mode=="compare"=>compare(Path::new(before),Path::new(after),Path::new(out)),
        _=>Err("usage: mistyvibe-external-suite run REPO FUZZER INPUT_DIR NEW_OUT | replay REPO CORPUS_JSON NEW_OUT | compare BEFORE AFTER COMPARISON_JSON".into())
    }
}
fn main() {
    match real_main() {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            eprintln!("suite: {error}");
            std::process::exit(1)
        }
    }
}
