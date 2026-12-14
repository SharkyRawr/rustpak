use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rustpak::Pak;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version = env!("CARGO_PKG_VERSION"))]
#[command(author = "Sophie Luna Schumann <me@sophie.lgbt>")]
#[command(about = "Quake/Half-Life Pak file manipulation utility")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    List {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
    },
    Extract {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
        #[arg(help = "Filename to extract")]
        path: String,
        #[arg(help = "Path to save to")]
        outfile: Option<String>,
        #[arg(
            short,
            long,
            help = "Recreate the directory structure -- This can potentially overwrite a lot of files you care about!!"
        )]
        recursive: bool,
    },
    Append {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
        #[arg(help = "File to append")]
        path: String,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    let result = match cli.command {
        Commands::List { pakfile } => list_pak_file(pakfile),
        Commands::Extract {
            pakfile,
            path,
            outfile,
            recursive,
        } => extract_file_from_pak_to_path(pakfile, &path, outfile.as_deref(), recursive)
            .map(|finalpath| eprintln!("Extracted: '{path}' to '{finalpath}'")),
        Commands::Append { pakfile, path } => add_file_to_pak(pakfile, &path),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Pak file error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn extract_file_from_pak_to_path(
    pakfile: String,
    path: &str,
    outfile: Option<&str>,
    recursive: bool,
) -> Result<String, Box<dyn Error>> {
    let pak = Pak::from_file(pakfile)?;
    let entry = pak
        .files
        .iter()
        .find(|pf| pf.name.eq(path))
        .ok_or("File not found in PakFile or other error!")?;

    let destination = match outfile {
        Some(out) => {
            let out_path = Path::new(out);
            if recursive
                && (out.ends_with('/')
                    || out.ends_with(std::path::MAIN_SEPARATOR)
                    || out_path.is_dir())
            {
                out_path.join(&entry.name)
            } else {
                out_path.to_path_buf()
            }
        }
        None if recursive => PathBuf::from(&entry.name),
        None => {
            let file_name = Path::new(&entry.name)
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Entry has no valid filename")?;
            PathBuf::from(file_name)
        }
    };

    let destination = destination
        .to_str()
        .ok_or("Destination path contains invalid UTF-8 characters")?;
    Ok(entry.save_to(destination, recursive || outfile.is_some())?)
}

fn list_pak_file(pakfile: String) -> Result<(), Box<dyn Error>> {
    let pak = Pak::from_file(pakfile)?;
    pak.files
        .iter()
        .for_each(|i| println!("{} - {} bytes", i.name, i.size));
    Ok(())
}

fn add_file_to_pak(pakpath: String, filepath: &str) -> Result<(), Box<dyn Error>> {
    let mut pak = Pak::from_file(pakpath.clone())?;
    pak.append_file(filepath.to_string(), filepath)?;
    pak.save(pakpath)
}
