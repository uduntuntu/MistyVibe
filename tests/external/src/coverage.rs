use crate::model::{Case, Result, read_json, write_json};
use crate::run::{capture, profile};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Function {
    pub file: String,
    pub label: String,
    pub count: u64,
    pub symbols: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Coverage {
    pub completeness: String,
    pub expected_profiles: Option<usize>,
    pub profiles: usize,
    pub functions: BTreeMap<String, Function>,
    pub regions: BTreeMap<String, u64>,
}
#[derive(Clone, Debug)]
pub struct Measured {
    pub group: String,
    pub dir: PathBuf,
    pub result: Value,
    pub coverage: Coverage,
    pub duplicate: Option<String>,
}
pub struct Build {
    pub binary: PathBuf,
    pub llvm: PathBuf,
    pub targets: Vec<(String, String, PathBuf)>,
    pub source: PathBuf,
}

fn logged(cmd: &mut Command, dir: &Path, name: &str) -> Result<Vec<u8>> {
    fs::create_dir_all(dir)?;
    let args: Vec<_> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|x| x.to_string_lossy())
        .collect();
    write_json(&dir.join(format!("{name}.argv.json")), &args)?;
    let out = cmd.output()?;
    // The raw LLVM export can include many megabytes of dependency
    // function records. Keep only the project export after filtering below;
    // raw profiles and exact command arguments allow full reconstruction.
    if name != "export" {
        fs::write(dir.join(format!("{name}.stdout")), &out.stdout)?;
    }
    fs::write(dir.join(format!("{name}.stderr")), &out.stderr)?;
    write_json(
        &dir.join(format!("{name}.status.json")),
        &json!({"code":out.status.code(),"success":out.status.success()}),
    )?;
    if !out.status.success() {
        return Err(format!("{name}: {}", String::from_utf8_lossy(&out.stderr)).into());
    }
    Ok(out.stdout)
}

fn files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut result = vec![];
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            result.extend(files(&p)?);
        } else if p.extension().is_some_and(|x| x == "rs") {
            result.push(p);
        }
    }
    result.sort();
    Ok(result)
}

pub fn build(repo: &Path, out: &Path) -> Result<Build> {
    let d = out.join("build");
    fs::create_dir_all(&d)?;
    let rustc = logged(Command::new("rustc").arg("-vV"), &d, "rustc")?;
    let host = String::from_utf8_lossy(&rustc)
        .lines()
        .find_map(|s| s.strip_prefix("host: "))
        .ok_or("rustc host missing")?
        .to_owned();
    let sysroot = String::from_utf8(logged(
        Command::new("rustc").args(["--print", "sysroot"]),
        &d,
        "sysroot",
    )?)?;
    let llvm = Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(host)
        .join("bin");
    logged(
        Command::new(llvm.join("llvm-cov")).arg("--version"),
        &d,
        "llvm-cov-version",
    )?;
    logged(
        Command::new(llvm.join("llvm-profdata")).arg("--version"),
        &d,
        "llvm-profdata-version",
    )?;
    // Git metadata is diagnostic; a source tarball can also be measured.
    let _ = logged(
        Command::new("git")
            .current_dir(repo)
            .args(["rev-parse", "HEAD"]),
        &d,
        "git-head",
    );
    let _ = logged(
        Command::new("git")
            .current_dir(repo)
            .args(["status", "--short"]),
        &d,
        "git-status",
    );
    let target = repo.join("target/mv-suite-coverage");
    let cargo = |args: &[&str]| {
        let mut cmd = Command::new("cargo");
        cmd.current_dir(repo)
            .args(args)
            .env("CARGO_TARGET_DIR", &target)
            .env("RUSTFLAGS", "-C instrument-coverage")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env("LLVM_PROFILE_FILE", "/dev/null");
        cmd
    };
    logged(&mut cargo(&["build", "--locked"]), &d, "build")?;
    let raw = logged(
        &mut cargo(&["test", "--locked", "--no-run", "--message-format=json"]),
        &d,
        "test-build",
    )?;
    let mut targets = vec![];
    for line in raw.split(|b| *b == b'\n') {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if v["reason"] == "compiler-artifact" && v["profile"]["test"] == true {
            if let Some(exe) = v["executable"].as_str() {
                let name = v["target"]["name"]
                    .as_str()
                    .ok_or("target name")?
                    .to_owned();
                let kind = if v["target"]["kind"]
                    .as_array()
                    .is_some_and(|x| x.iter().any(|k| k == "test"))
                {
                    "integration"
                } else {
                    "unit"
                };
                targets.push((name, kind.into(), PathBuf::from(exe)));
            }
        }
    }
    targets.sort();
    let sink = d.join("profile-sink.o");
    let sink_source = Path::new(env!("CARGO_MANIFEST_DIR")).join("profile_sink.rs");
    logged(
        Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-type=lib",
                "--emit=obj",
                "-C",
                "panic=abort",
                "-C",
                "opt-level=2",
            ])
            .arg(sink_source)
            .arg("-o")
            .arg(&sink),
        &d,
        "compile-sink",
    )?;
    let mut link = cargo(&["rustc", "--locked", "--bin", "mistyvibe", "--", "-C"]);
    link.arg(format!("link-arg={}", sink.display()));
    logged(&mut link, &d, "link-sink")?;
    let binary = target.join("debug/mistyvibe");
    // Preserve the exact coverage objects before a subsequent rebuild can
    // overwrite them. Executions still use Cargo's original binary paths.
    let objects = d.join("objects");
    fs::create_dir(&objects)?;
    fs::copy(&binary, objects.join("mistyvibe"))?;
    let mut inventory = vec![json!({"source":binary,"archive":"mistyvibe"})];
    for (_, _, exe) in &targets {
        let name = exe.file_name().ok_or("test executable name missing")?;
        fs::copy(exe, objects.join(name))?;
        inventory.push(json!({"source":exe,"archive":name.to_string_lossy()}));
    }
    write_json(&objects.join("inventory.json"), &inventory)?;
    Ok(Build {
        binary,
        llvm,
        targets,
        source: repo.join("src"),
    })
}

fn normalized(path: &str, source: &Path) -> Option<String> {
    let path = Path::new(path);
    path.strip_prefix(source)
        .ok()
        .map(|p| format!("src/{}", p.display()))
}
pub fn measure(
    build: &Build,
    dir: &Path,
    object: &Path,
    expected: Option<usize>,
) -> Result<Coverage> {
    let mut raw = vec![];
    let mut placeholders = vec![];
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.extension().is_some_and(|x| x == "profraw") {
            if p.metadata()?.len() > 0 {
                raw.push(p);
            } else {
                placeholders.push(p);
            }
        }
    }
    raw.sort();
    placeholders.sort();
    write_json(
        &dir.join("profile-files.json"),
        &json!({"nonempty":raw,"empty":placeholders}),
    )?;
    let mut cv = Coverage {
        profiles: raw.len(),
        expected_profiles: expected,
        completeness: if raw.is_empty() {
            "missing"
        } else if expected == Some(raw.len()) {
            "complete"
        } else {
            "partial"
        }
        .into(),
        ..Default::default()
    };
    if raw.is_empty() {
        write_json(&dir.join("coverage.json"), &cv)?;
        return Ok(cv);
    }
    let merged = dir.join("merged.profdata");
    let mut merge = Command::new(build.llvm.join("llvm-profdata"));
    merge
        .args(["merge", "-sparse"])
        .args(&raw)
        .arg("-o")
        .arg(&merged);
    let mut export = Command::new(build.llvm.join("llvm-cov"));
    export
        .arg("export")
        .arg(object)
        .arg(format!("-instr-profile={}", merged.display()))
        .args(files(&build.source)?);
    let data =
        match logged(&mut merge, dir, "merge").and_then(|_| logged(&mut export, dir, "export")) {
            Ok(data) => data,
            Err(e) => {
                cv.completeness = "missing".into();
                fs::write(dir.join("coverage-error.txt"), e.to_string())?;
                write_json(&dir.join("coverage.json"), &cv)?;
                return Ok(cv);
            }
        };
    if fs::metadata(dir.join("export.stderr"))?.len() != 0
        || fs::metadata(dir.join("merge.stderr"))?.len() != 0
    {
        cv.completeness = "partial".into();
    }
    let mut doc: Value = serde_json::from_slice(&data)?;
    for dataset in doc["data"].as_array_mut().ok_or("invalid LLVM export")? {
        if let Some(functions) = dataset["functions"].as_array_mut() {
            functions.retain(|f| {
                f["regions"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|r| r[5].as_u64())
                    .and_then(|index| f["filenames"][index as usize].as_str())
                    .and_then(|p| normalized(p, &build.source))
                    .is_some()
            });
        }
        if let Some(files) = dataset["files"].as_array_mut() {
            files.retain(|f| {
                f["filename"]
                    .as_str()
                    .and_then(|p| normalized(p, &build.source))
                    .is_some()
            });
        }
    }
    fs::write(dir.join("export.project.json"), serde_json::to_vec(&doc)?)?;
    for dataset in doc["data"].as_array().ok_or("invalid LLVM export")? {
        for f in dataset["functions"].as_array().into_iter().flatten() {
            let Some(regions) = f["regions"].as_array() else {
                continue;
            };
            let Some(first) = regions.first().and_then(Value::as_array) else {
                continue;
            };
            let Some(file) = f["filenames"][first[5].as_u64().unwrap() as usize]
                .as_str()
                .and_then(|p| normalized(p, &build.source))
            else {
                continue;
            };
            let label = fs::read_to_string(build.source.join(file.strip_prefix("src/").unwrap()))?
                .lines()
                .nth(first[0].as_u64().unwrap() as usize - 1)
                .unwrap_or("")
                .trim()
                .to_owned();
            let key = format!("{file}:{}:{}-{}:{}", first[0], first[1], first[2], first[3]);
            let entry = cv.functions.entry(key.clone()).or_insert_with(|| Function {
                file,
                label,
                count: 0,
                symbols: vec![],
            });
            entry.count += f["count"].as_u64().ok_or("missing count")?;
            if let Some(n) = f["name"].as_str() {
                entry.symbols.push(n.into());
            }
            for r in regions.iter().filter_map(Value::as_array) {
                let Some(path) = f["filenames"][r[5].as_u64().unwrap() as usize]
                    .as_str()
                    .and_then(|p| normalized(p, &build.source))
                else {
                    continue;
                };
                let id = format!("{key}|{path}:{}:{}-{}:{}:{}", r[0], r[1], r[2], r[3], r[7]);
                *cv.regions.entry(id).or_default() +=
                    r[4].as_u64().ok_or("missing region count")?;
            }
        }
    }
    write_json(&dir.join("coverage.json"), &cv)?;
    Ok(cv)
}

pub fn has_gap(measured: &[Measured], file: &str) -> bool {
    let mut regions = BTreeMap::<String, u64>::new();
    for m in measured {
        for (r, n) in &m.coverage.regions {
            if r.starts_with(file) {
                *regions.entry(r.clone()).or_default() += n;
            }
        }
    }
    regions.values().any(|n| *n == 0)
}

pub fn measure_cases(
    build: &Build,
    out: &Path,
    cases: &[Case],
    prior: &mut Vec<Measured>,
) -> Result<()> {
    for case in cases {
        let d = out.join("external").join(&case.id);
        let result: Value = read_json(&d.join("result.json"))?;
        let expected = result["expected_profiles"].as_u64().map(|v| v as usize);
        let cv = measure(build, &d, &build.binary, expected)?;
        let mut signature = serde_json::to_value(case)?;
        signature.as_object_mut().unwrap().remove("id");
        let duplicate = prior
            .iter()
            .filter(|x| x.group == "external")
            .find_map(|m| {
                let mut other: Value = read_json(&m.dir.join("case.json")).ok()?;
                other.as_object_mut()?.remove("id");
                (other == signature).then(|| m.result["id"].as_str().unwrap_or("").to_owned())
            });
        println!(
            "{}: {} / {}{}",
            case.id,
            result["outcome"],
            cv.completeness,
            if duplicate.is_some() {
                " / duplicate"
            } else {
                ""
            }
        );
        prior.push(Measured {
            group: "external".into(),
            dir: d,
            result,
            coverage: cv,
            duplicate,
        });
    }
    Ok(())
}

pub fn rust_tests(build: &Build, out: &Path, abi: bool) -> Result<Vec<Measured>> {
    let mut result = vec![];
    for (name, group, binary) in &build.targets {
        let list = out.join("discovery").join(format!(
            "{name}-{group}-{}",
            binary.file_name().unwrap().to_string_lossy()
        ));
        fs::create_dir_all(&list)?;
        let raw = logged(
            Command::new(binary)
                .args(["--list", "--format", "terse"])
                .env("LLVM_PROFILE_FILE", list.join("%p.profraw")),
            &list,
            "list",
        )?;
        for line in String::from_utf8_lossy(&raw).lines() {
            let Some(test) = line.strip_suffix(": test") else {
                continue;
            };
            let d = out
                .join(group)
                .join(format!("{name}-{}", test.replace("::", "-")));
            fs::create_dir_all(&d)?;
            let temp = d.join("tmp");
            fs::create_dir_all(&temp)?;
            let mut cmd = Command::new(binary);
            cmd.args(["--exact", test, "--nocapture"])
                .env("TMPDIR", temp);
            let default = (name == "cli"
                && test == "default_policy_denies_mutation_or_fails_closed")
                || (name == "fuzzer" && test == "default_policy_does_not_change_fixture");
            let cli = name == "cli" || name == "fuzzer";
            let expected = if default {
                Some(if abi { 2 } else { 1 })
            } else if cli {
                Some(
                    if test == "direct_success_and_failure_viewport"
                        || test == "mutation_campaign_is_reproducible"
                    {
                        3
                    } else {
                        2
                    },
                )
            } else if name == "viewport" {
                Some(1)
            } else {
                None
            };
            let profiles = profile(&mut cmd, &d, default)?;
            let execution = capture(&mut cmd, &d, "actual", b"", "pipe", Duration::from_secs(30))?;
            drop(profiles);
            let r = json!({"id":format!("{name}::{test}"),"operation":test,"outcome":if execution.success(){"pass"}else{"fail"}});
            write_json(&d.join("result.json"), &r)?;
            let object = if cli { &build.binary } else { binary };
            let coverage = measure(
                build,
                &d,
                object,
                expected.or_else(|| (group == "unit").then_some(1)),
            )?;
            result.push(Measured {
                group: group.clone(),
                dir: d,
                result: r,
                coverage,
                duplicate: None,
            });
        }
    }
    Ok(result)
}

fn metrics(runs: &[&Measured], key: &str) -> Value {
    let mapped: Vec<_> = runs
        .iter()
        .filter_map(|m| m.coverage.functions.get(key).map(|f| (*m, f.count)))
        .collect();
    let positive: Vec<_> = mapped.iter().filter(|(_, n)| *n > 0).collect();
    let complete: Vec<_> = mapped
        .iter()
        .filter(|(m, _)| m.coverage.completeness == "complete")
        .collect();
    let calls = (!mapped.is_empty()).then(|| mapped.iter().map(|(_, n)| *n).sum::<u64>());
    let complete_calls =
        (!complete.is_empty()).then(|| complete.iter().map(|(_, n)| *n).sum::<u64>());
    json!({"observed_calls":calls,"complete_calls":complete_calls,
        "test_cases":(!mapped.is_empty()).then_some(positive.len()),
        "operations":(!mapped.is_empty()).then(||positive.iter().filter_map(|(m,_)|m.result["operation"].as_str()).collect::<BTreeSet<_>>().len()),
        "incomplete_or_unmapped_cases":runs.len()-complete.len()})
}
pub fn summarize(build: &Build, out: &Path, measured: &[Measured]) -> Result<()> {
    let active: Vec<_> = measured.iter().filter(|m| m.duplicate.is_none()).collect();
    let external: Vec<_> = active
        .iter()
        .copied()
        .filter(|m| m.group == "external")
        .collect();
    let unit: Vec<_> = active
        .iter()
        .copied()
        .filter(|m| m.group == "unit")
        .collect();
    let integration: Vec<_> = active
        .iter()
        .copied()
        .filter(|m| m.group == "integration")
        .collect();
    let mut all = BTreeMap::new();
    for m in &active {
        for (key, f) in &m.coverage.functions {
            all.entry(key.clone()).or_insert(f);
        }
    }
    let mut scores = vec![];
    for (k, f) in all {
        scores.push(json!({"function":k,"file":f.file,"label":f.label,
            "external":metrics(&external,&k),"unit":metrics(&unit,&k),"integration":metrics(&integration,&k)}));
    }
    scores.sort_by(|a, b| {
        b["external"]["observed_calls"]
            .as_u64()
            .cmp(&a["external"]["observed_calls"].as_u64())
    });
    write_json(&out.join("function-scores.json"), &scores)?;
    let mut table = String::from(
        "function\tlabel\texternal_points\texternal_test_cases\texternal_operations\texternal_incomplete_cases\tunit_calls\tintegration_calls\n",
    );
    let cell = |v: &Value| {
        if v.is_null() {
            String::new()
        } else {
            v.to_string()
        }
    };
    for s in &scores {
        table.push_str(&format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            s["function"].as_str().unwrap(),
            s["label"].as_str().unwrap().replace('\t', " "),
            cell(&s["external"]["observed_calls"]),
            cell(&s["external"]["test_cases"]),
            cell(&s["external"]["operations"]),
            cell(&s["external"]["incomplete_or_unmapped_cases"]),
            cell(&s["unit"]["observed_calls"]),
            cell(&s["integration"]["observed_calls"])
        ));
    }
    fs::write(out.join("function-scores.tsv"), table)?;
    let mut seen = BTreeSet::new();
    let mut contexts = BTreeSet::new();
    let mut quality = vec![];
    let mut region_counts = BTreeMap::<String, u64>::new();
    for m in measured.iter().filter(|m| m.group == "external") {
        let hits: BTreeSet<_> = m
            .coverage
            .regions
            .iter()
            .filter(|(_, n)| **n > 0)
            .map(|(r, _)| r.clone())
            .collect();
        let uses: BTreeSet<_> = m
            .coverage
            .functions
            .iter()
            .filter(|(_, f)| f.count > 0)
            .map(|(k, _)| {
                (
                    k.clone(),
                    m.result["operation"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        quality.push(json!({"result":m.result,"measurement":m.coverage.completeness,"duplicate_of":m.duplicate,
            "new_regions":if m.duplicate.is_none(){hits.difference(&seen).cloned().collect::<Vec<_>>()}else{vec![]},
            "new_function_contexts":if m.duplicate.is_none(){uses.difference(&contexts).cloned().collect::<Vec<_>>()}else{vec![]}}));
        if m.duplicate.is_none() {
            seen.extend(hits);
            contexts.extend(uses);
            for (r, n) in &m.coverage.regions {
                *region_counts.entry(r.clone()).or_default() += n;
            }
        }
    }
    write_json(&out.join("quality.json"), &quality)?;
    write_json(&out.join("region-counts.json"), &region_counts)?;
    let mut summary = serde_json::Map::new();
    for group in ["external", "unit", "integration"] {
        let group_runs: Vec<_> = measured.iter().filter(|m| m.group == group).collect();
        let mut outcomes = BTreeMap::new();
        let mut completeness = BTreeMap::new();
        for m in &group_runs {
            *outcomes
                .entry(m.result["outcome"].as_str().unwrap_or("unknown"))
                .or_insert(0) += 1;
            *completeness.entry(&m.coverage.completeness).or_insert(0) += 1;
        }
        summary.insert(
            group.into(),
            json!({"runs":group_runs.len(),"outcomes":outcomes,"measurement":completeness,
            "duplicate_cases":group_runs.iter().filter(|m|m.duplicate.is_some()).count()}),
        );
    }
    write_json(&out.join("summary.json"), &summary)?;
    println!("{}", serde_json::to_string_pretty(&summary)?);
    let profiles: Vec<_> = external
        .iter()
        .filter(|m| m.coverage.completeness != "missing")
        .map(|m| m.dir.join("merged.profdata"))
        .filter(|p| p.exists())
        .collect();
    if !profiles.is_empty() {
        let d = out.join("external-aggregate");
        fs::create_dir_all(&d)?;
        let merged = d.join("merged.profdata");
        logged(
            Command::new(build.llvm.join("llvm-profdata"))
                .args(["merge", "-sparse"])
                .args(&profiles)
                .arg("-o")
                .arg(&merged),
            &d,
            "merge",
        )?;
        logged(
            Command::new(build.llvm.join("llvm-cov"))
                .arg("report")
                .arg(&build.binary)
                .arg(format!("-instr-profile={}", merged.display()))
                .args(files(&build.source)?),
            &d,
            "report",
        )?;
    }
    Ok(())
}
