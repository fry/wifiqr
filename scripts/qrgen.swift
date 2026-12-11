// Make a QR code PNG for tests: swift scripts/qrgen.swift 'WIFI:T:WPA;S:Net;P:pw;;' out.png
import CoreImage
import AppKit
let args = CommandLine.arguments
let f = CIFilter(name: "CIQRCodeGenerator")!
f.setValue(args[1].data(using: .utf8)!, forKey: "inputMessage")
f.setValue("M", forKey: "inputCorrectionLevel")
let img = f.outputImage!.transformed(by: CGAffineTransform(scaleX: 10, y: 10))
let rep = NSCIImageRep(ciImage: img)
let ns = NSImage(size: rep.size); ns.addRepresentation(rep)
let tiff = ns.tiffRepresentation!
let png = NSBitmapImageRep(data: tiff)!.representation(using: .png, properties: [:])!
try! png.write(to: URL(fileURLWithPath: args[2]))
