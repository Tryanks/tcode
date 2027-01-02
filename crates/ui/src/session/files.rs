use super::ClientUi;
use std::path::PathBuf;

pub(crate) enum Picker {
    Save {
        directory: PathBuf,
        name: String,
    },
    #[cfg(feature = "native-dialogs")]
    Folder(String),
    #[cfg(feature = "native-dialogs")]
    Attachments,
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct Prompts(pub Option<(Picker, async_channel::Sender<Vec<PathBuf>>)>);

impl ClientUi {
    pub(crate) fn pick(&mut self, picker: Picker) -> async_channel::Receiver<Vec<PathBuf>> {
        let (answer, receiver) = async_channel::bounded(1);
        if self.is_browser() {
            return receiver;
        }
        #[cfg(test)]
        if self.has_global::<Prompts>() {
            self.default_global::<Prompts>().0 = Some((picker, answer));
            return receiver;
        }
        #[cfg(feature = "native-dialogs")]
        {
            let executor = self.local.clone();
            self.native(move |host| {
                let dialog = rfd::AsyncFileDialog::new().set_parent(host.window);
                executor
                    .spawn(async move {
                        let picked = match picker {
                            Picker::Save { directory, name } => dialog
                                .set_directory(directory)
                                .set_file_name(name)
                                .save_file()
                                .await
                                .map(|p| vec![p]),
                            Picker::Folder(title) => {
                                dialog.set_title(title).pick_folder().await.map(|p| vec![p])
                            }
                            Picker::Attachments => dialog.pick_files().await,
                        };
                        if let Some(files) = picked {
                            let _ = answer
                                .try_send(files.into_iter().map(|f| f.path().to_owned()).collect());
                        }
                    })
                    .detach();
            });
        }
        receiver
    }
}
