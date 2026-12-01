package css

import gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"

func mediaScreenOrPrint(name string) gcss.Media {
	if name == "print" {
		return gcss.MediaPrint
	}
	return gcss.MediaScreen
}
