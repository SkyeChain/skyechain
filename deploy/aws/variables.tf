variable "account_id" {
  description = "The AWS account the node belongs in."
  type        = string
}

variable "region" {
  description = "AWS region. Signers of one realm should not share one."
  type        = string
}

variable "profile" {
  description = "AWS CLI profile to use. Null uses the usual AWS environment."
  type        = string
  default     = null
}

variable "name" {
  description = "Prefix for everything created."
  type        = string
  default     = "skyechain-node"
}

variable "image_tag" {
  description = "Tag of the image pushed to the repository this creates."
  type        = string
}

variable "options" {
  description = "Options for skyechain-node, such as [\"--new\", \"NAME\"] or [\"--join\", \"HOST#CODE\", \"--hunt\", \"NAME\", \"--stake\", \"1000\"]."
  type        = list(string)

  validation {
    condition     = contains(var.options, "--new") != contains(var.options, "--join")
    error_message = "Give either --new or --join."
  }
}

variable "passphrase_parameter" {
  description = "Name of the SSM SecureString holding the wallet passphrase. Create it yourself: Terraform never reads it."
  type        = string
  default     = "/skyechain/passphrase"
}

variable "instance_type" {
  description = "An Arm instance type."
  type        = string
  default     = "t4g.small"
}

variable "disk_gb" {
  description = "Size of the disk for the ledger and the keys."
  type        = number
  default     = 10
}

variable "folder" {
  description = "Folder on the disk for the wallet, keys and ledger. A new name starts the node afresh and keeps the old folder."
  type        = string
  default     = "node"

  validation {
    condition     = can(regex("^[a-z0-9-]+$", var.folder))
    error_message = "Use lowercase letters, digits and dashes."
  }
}

variable "explorer" {
  description = "Let block explorers read this node over HTTPS through CloudFront. Changing it restarts the node."
  type        = bool
  default     = false
}
