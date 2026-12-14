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
        #[arg(
            help = "Filename to extract (or destination directory with --all)",
            required_unless_present = "all"
        )]
        path: Option<String>,
        #[arg(help = "Path to save to")]
        outfile: Option<String>,
        #[arg(
            short,
            long,
            help = "Recreate the directory structure -- This can potentially overwrite a lot of files you care about!!"
        )]
        recursive: bool,
        #[arg(long, help = "Extract all files from the archive")]
        all: bool,
    },
    Append {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
        #[arg(help = "File to append")]
        path: String,
        #[arg(
            long = "as",
            value_name = "ARCHIVE_PATH",
            help = "Name/path to store the file under inside the archive"
        )]
        archive_path: Option<String>,
    },
    Create {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
    },
    Remove {
        #[arg(help = "Path to .pak file")]
        pakfile: String,
        #[arg(help = "Filename to remove")]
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
            all,
        } => {
            if all {
                let destination = outfile.as_deref().or(path.as_deref());
                extract_all_from_pak(pakfile, destination, recursive)
                    .map(|count| eprintln!("Extracted {count} files"))
            } else {
                match path {
                    Some(path) => {
                        extract_file_from_pak_to_path(pakfile, &path, outfile.as_deref(), recursive)
                            .map(|finalpath| eprintln!("Extracted: '{path}' to '{finalpath}'"))
                    }
                    None => Err("Missing filename to extract".into()),
                }
            }
        }
        Commands::Append {
            pakfile,
            path,
            archive_path,
        } => {
            let archive_path = archive_path.as_deref().unwrap_or(&path);
            add_file_to_pak(pakfile, &path, archive_path)
        }
        Commands::Create { pakfile } => create_pak_file(pakfile),
        Commands::Remove { pakfile, path } => remove_file_from_pak(pakfile, &path),
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Pak file error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn entry_basename(name: &str) -> Result<&str, Box<dyn Error>> {
    let file_name = Path::new(name)
        .file_name()
        .and_then(|file_name| file_name.to_str())
        .ok_or("Entry has no valid filename")?;
    Ok(file_name)
}

fn destination_for_entry(
    entry_name: &str,
    outfile: Option<&str>,
    recursive: bool,
    extract_all: bool,
) -> Result<PathBuf, Box<dyn Error>> {
    match outfile {
        Some(out) => {
            let out_path = Path::new(out);
            let is_dir =
                out.ends_with('/') || out.ends_with(std::path::MAIN_SEPARATOR) || out_path.is_dir();
            if extract_all || (recursive && is_dir) {
                let relative = if recursive {
                    PathBuf::from(entry_name)
                } else {
                    PathBuf::from(entry_basename(entry_name)?)
                };
                Ok(out_path.join(relative))
            } else {
                Ok(out_path.to_path_buf())
            }
        }
        None if recursive => Ok(PathBuf::from(entry_name)),
        None => Ok(PathBuf::from(entry_basename(entry_name)?)),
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

    let destination = destination_for_entry(&entry.name, outfile, recursive, false)?;
    let destination = destination
        .to_str()
        .ok_or("Destination path contains invalid UTF-8 characters")?;
    Ok(entry.save_to(destination, recursive || outfile.is_some())?)
}

fn extract_all_from_pak(
    pakfile: String,
    outfile: Option<&str>,
    recursive: bool,
) -> Result<usize, Box<dyn Error>> {
    let pak = Pak::from_file(pakfile)?;
    for entry in &pak.files {
        let destination = destination_for_entry(&entry.name, outfile, recursive, true)?;
        let destination = destination
            .to_str()
            .ok_or("Destination path contains invalid UTF-8 characters")?;
        entry
            .save_to(destination, recursive || outfile.is_some())
            .map_err(|e| format!("Failed to extract '{}': {e}", entry.name))?;
    }
    Ok(pak.files.len())
}

fn list_pak_file(pakfile: String) -> Result<(), Box<dyn Error>> {
    let pak = Pak::from_file(pakfile)?;
    pak.files
        .iter()
        .for_each(|i| println!("{} - {} bytes", i.name, i.size));
    Ok(())
}

fn add_file_to_pak(
    pakpath: String,
    filepath: &str,
    archive_path: &str,
) -> Result<(), Box<dyn Error>> {
    let mut pak = Pak::from_file(pakpath.clone())?;
    pak.append_file(filepath.to_string(), archive_path)?;
    pak.save(pakpath)
}

fn create_pak_file(pakfile: String) -> Result<(), Box<dyn Error>> {
    if Path::new(&pakfile).exists() {
        return Err("Archive already exists!".into());
    }
    let mut pak = Pak::new();
    pak.save(pakfile)
}

fn remove_file_from_pak(pakpath: String, filename: &str) -> Result<(), Box<dyn Error>> {
    let mut pak = Pak::from_file(pakpath.clone())?;
    pak.remove_file(filename)?;
    pak.save(pakpath)
}
