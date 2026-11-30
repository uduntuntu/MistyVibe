use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

fn main() {
    let executable = "/usr/bin/pkcs11-tool";
    let argument = "--login -O";
    let command = format!("{} {}", executable, argument);

        println!("{}", command);

        let mut child = Command::new("/usr/bin/script")
            .args(["-q", "-e", "-c", &command, "/dev/null"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("Failed to execute command");

        let stdout = child.stdout.take().unwrap();
        let mut lines = BufReader::new(stdout).lines();
        let mut last_line = String::new();

    while let Some(Ok(line)) = lines.next() {
//        println!("{}", line);
        last_line = line;
    }

    let status = child.wait().unwrap();

    if status.success() {
        println!("success: {}", last_line);
    } else {
        println!("fail: {}", last_line);
    }
}
