terraform {
  required_version = "~> 1.10"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.0"
    }
  }
  # Where the state lives is given to `terraform init`, see ../README.md.
  backend "s3" {
    encrypt      = true
    use_lockfile = true
  }
}

provider "aws" {
  region  = var.region
  profile = var.profile
  # Refuse to touch any other account, whatever the profile points at.
  allowed_account_ids = [var.account_id]
  default_tags {
    tags = { Project = "skyechain", Node = var.name, ManagedBy = "terraform" }
  }
}
